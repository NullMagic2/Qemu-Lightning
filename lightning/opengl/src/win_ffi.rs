// Module: qemu_lightning.opengl.win_ffi
// Purpose: Minimal Win32/WGL/SetupAPI/Advapi32/COM/TlHelp32/Psapi/Vulkan ABI bindings for lightning-opengl.
// Created: 2026-12-25
// Architecture: Real #[cfg(windows)] extern imports paired with #[cfg(not(windows))] stubs so all
// Windows tools, installers, and acceptance binaries compile and typecheck on Linux with -Dwarnings.

#![allow(non_camel_case_types, non_snake_case, dead_code)]

use std::ffi::c_void;

pub type BOOL = i32;
pub type BOOLEAN = u8;
pub type BYTE = u8;
pub type WORD = u16;
pub type DWORD = u32;
pub type LONG = i32;
pub type ULONG = u32;
pub type UINT = u32;
pub type INT = i32;
pub type HRESULT = i32;
pub type LSTATUS = i32;
pub type ATOM = u16;
pub type WPARAM = usize;
pub type LPARAM = isize;
pub type LRESULT = isize;
pub type COLORREF = u32;
pub type REGSAM = u32;
pub type ACCESS_MASK = u32;
pub type HANDLE = *mut c_void;
pub type HINSTANCE = *mut c_void;
pub type HMODULE = *mut c_void;
pub type HWND = *mut c_void;
pub type HDC = *mut c_void;
pub type HGLRC = *mut c_void;
pub type HICON = *mut c_void;
pub type HCURSOR = *mut c_void;
pub type HBRUSH = *mut c_void;
pub type HKEY = *mut c_void;
pub type HWINSTA = *mut c_void;
pub type HDEVINFO = *mut c_void;
pub type PSID = *mut c_void;
pub type PACL = *mut c_void;
pub type PSECURITY_DESCRIPTOR = *mut c_void;
pub type LPPROC_THREAD_ATTRIBUTE_LIST = *mut c_void;
pub type FARPROC = *const c_void;
pub type PROC = *const c_void;

pub type GLenum = u32;
pub type GLuint = u32;
pub type GLint = i32;
pub type GLsizei = i32;
pub type GLfloat = f32;
pub type GLbitfield = u32;
pub type GLubyte = u8;
pub type GLushort = u16;

pub type WNDPROC = unsafe extern "system" fn(HWND, UINT, WPARAM, LPARAM) -> LRESULT;
pub type WNDENUMPROC = unsafe extern "system" fn(HWND, LPARAM) -> BOOL;

pub const FALSE: BOOL = 0;
pub const TRUE: BOOL = 1;
pub const INVALID_HANDLE_VALUE: HANDLE = (-1isize) as HANDLE;
pub const MAX_PATH: usize = 260;

// Common Win32 error codes
pub const ERROR_SUCCESS: DWORD = 0;
pub const ERROR_FILE_NOT_FOUND: DWORD = 2;
pub const ERROR_PATH_NOT_FOUND: DWORD = 3;
pub const ERROR_ACCESS_DENIED: DWORD = 5;
pub const ERROR_INVALID_HANDLE: DWORD = 6;
pub const ERROR_NOT_ENOUGH_MEMORY: DWORD = 8;
pub const ERROR_INVALID_DATA: DWORD = 13;
pub const ERROR_GEN_FAILURE: DWORD = 31;
pub const ERROR_LOCK_VIOLATION: DWORD = 33;
pub const ERROR_SHARING_VIOLATION: DWORD = 32;
pub const ERROR_INVALID_PARAMETER: DWORD = 87;
pub const ERROR_INSUFFICIENT_BUFFER: DWORD = 122;
pub const ERROR_MOD_NOT_FOUND: DWORD = 126;
pub const ERROR_BAD_PATHNAME: DWORD = 161;
pub const ERROR_BUSY: DWORD = 170;
pub const ERROR_ALREADY_EXISTS: DWORD = 183;
pub const ERROR_FILENAME_EXCED_RANGE: DWORD = 206;
pub const ERROR_MORE_DATA: DWORD = 234;
pub const ERROR_NO_MORE_ITEMS: DWORD = 259;
pub const ERROR_FILE_INVALID: DWORD = 1006;
pub const ERROR_INVALID_DLL: DWORD = 1154;
pub const ERROR_NOT_FOUND: DWORD = 1168;
pub const ERROR_TIMEOUT: DWORD = 1460;
pub const ERROR_UNSUPPORTED_TYPE: DWORD = 1630;
pub const ERROR_DEVICE_NOT_AVAILABLE: DWORD = 4319;
pub const ERROR_ACCESS_DISABLED_BY_POLICY: DWORD = 1260;
pub const ERROR_BAD_ENVIRONMENT: DWORD = 10;

// File/handle constants
pub const GENERIC_READ: DWORD = 0x8000_0000;
pub const GENERIC_WRITE: DWORD = 0x4000_0000;
pub const FILE_READ_ATTRIBUTES: DWORD = 0x0080;
pub const FILE_SHARE_READ: DWORD = 0x0000_0001;
pub const FILE_SHARE_WRITE: DWORD = 0x0000_0002;
pub const FILE_SHARE_DELETE: DWORD = 0x0000_0004;
pub const CREATE_NEW: DWORD = 1;
pub const CREATE_ALWAYS: DWORD = 2;
pub const OPEN_EXISTING: DWORD = 3;
pub const FILE_ATTRIBUTE_DIRECTORY: DWORD = 0x0000_0010;
pub const FILE_ATTRIBUTE_NORMAL: DWORD = 0x0000_0080;
pub const FILE_ATTRIBUTE_TEMPORARY: DWORD = 0x0000_0100;
pub const FILE_ATTRIBUTE_REPARSE_POINT: DWORD = 0x0000_0400;
pub const FILE_FLAG_BACKUP_SEMANTICS: DWORD = 0x0200_0000;
pub const FILE_FLAG_OPEN_REPARSE_POINT: DWORD = 0x0020_0000;
pub const FILE_FLAG_DELETE_ON_CLOSE: DWORD = 0x0400_0000;
pub const INVALID_FILE_ATTRIBUTES: DWORD = 0xFFFF_FFFF;
pub const FILE_TYPE_DISK: DWORD = 0x0001;
pub const FILE_BEGIN: DWORD = 0;
pub const FILE_NAME_NORMALIZED: DWORD = 0x0;
pub const HANDLE_FLAG_INHERIT: DWORD = 0x0000_0001;
pub const DUPLICATE_SAME_ACCESS: DWORD = 0x0000_0002;
pub const STD_INPUT_HANDLE: DWORD = (-10i32) as DWORD;
pub const STD_OUTPUT_HANDLE: DWORD = (-11i32) as DWORD;
pub const STD_ERROR_HANDLE: DWORD = (-12i32) as DWORD;
pub const MOVEFILE_REPLACE_EXISTING: DWORD = 0x1;

// Wait / process / thread constants
pub const INFINITE: DWORD = 0xFFFF_FFFF;
pub const WAIT_OBJECT_0: DWORD = 0;
pub const WAIT_ABANDONED: DWORD = 0x0000_0080;
pub const WAIT_TIMEOUT: DWORD = 0x0000_0102;
pub const WAIT_FAILED: DWORD = 0xFFFF_FFFF;
pub const STILL_ACTIVE: DWORD = 259;
pub const STARTF_USESTDHANDLES: DWORD = 0x0000_0100;
pub const EXTENDED_STARTUPINFO_PRESENT: DWORD = 0x0008_0000;
pub const CREATE_NO_WINDOW: DWORD = 0x0800_0000;
pub const PROC_THREAD_ATTRIBUTE_HANDLE_LIST: usize = 0x0002_0002;
pub const SYNCHRONIZE: DWORD = 0x0010_0000;
pub const PROCESS_VM_READ: DWORD = 0x0010;
pub const PROCESS_QUERY_INFORMATION: DWORD = 0x0400;
pub const THREAD_SUSPEND_RESUME: DWORD = 0x0002;
pub const THREAD_GET_CONTEXT: DWORD = 0x0008;
pub const TH32CS_SNAPPROCESS: DWORD = 0x0000_0002;
pub const TH32CS_SNAPTHREAD: DWORD = 0x0000_0004;
pub const TH32CS_SNAPMODULE: DWORD = 0x0000_0008;
pub const CONTEXT_CONTROL_AMD64: DWORD = 0x0010_0001;
pub const CONTEXT_CONTROL_X86: DWORD = 0x0001_0001;

// Module / Window station constants
pub const LOAD_WITH_ALTERED_SEARCH_PATH: DWORD = 0x0000_0008;
pub const GET_MODULE_HANDLE_EX_FLAG_PIN: DWORD = 0x0000_0001;
pub const UOI_FLAGS: INT = 1;
pub const WSF_VISIBLE: DWORD = 0x0001;

// Window / GDI / WGL constants
pub const CS_OWNDC: UINT = 0x0020;
pub const WS_OVERLAPPEDWINDOW: DWORD = 0x00CF_0000;
pub const WS_POPUP: DWORD = 0x8000_0000;
pub const WS_VISIBLE: DWORD = 0x1000_0000;
pub const WS_EX_NOACTIVATE: DWORD = 0x0800_0000;
pub const CW_USEDEFAULT: INT = 0x8000_0000u32 as INT;
pub const HWND_TOP: HWND = 0 as HWND;
pub const HWND_TOPMOST: HWND = (-1isize) as HWND;
pub const SWP_NOSIZE: UINT = 0x0001;
pub const SWP_NOMOVE: UINT = 0x0002;
pub const SWP_NOZORDER: UINT = 0x0004;
pub const SWP_NOACTIVATE: UINT = 0x0010;
pub const SWP_SHOWWINDOW: UINT = 0x0040;
pub const SWP_ASYNCWINDOWPOS: UINT = 0x4000;
pub const SW_HIDE: INT = 0;
pub const SW_SHOWNOACTIVATE: INT = 4;
pub const SW_MAXIMIZE: INT = 3;
pub const SM_CXMINTRACK: INT = 34;
pub const GW_OWNER: UINT = 4;
pub const GWL_EXSTYLE: INT = -20;
pub const WM_CLOSE: UINT = 0x0010;
pub const WM_QUIT: UINT = 0x0012;
pub const PM_REMOVE: UINT = 0x0001;
pub const CLR_INVALID: COLORREF = 0xFFFF_FFFF;

pub const PFD_DOUBLEBUFFER: DWORD = 0x0000_0001;
pub const PFD_DRAW_TO_WINDOW: DWORD = 0x0000_0004;
pub const PFD_SUPPORT_OPENGL: DWORD = 0x0000_0020;
pub const PFD_TYPE_RGBA: BYTE = 0;
pub const PFD_MAIN_PLANE: BYTE = 0;

// OpenGL constants
pub const GL_NO_ERROR: GLenum = 0;
pub const GL_TRIANGLES: GLenum = 0x0004;
pub const GL_BACK: GLenum = 0x0405;
pub const GL_DEPTH_TEST: GLenum = 0x0B71;
pub const GL_DITHER: GLenum = 0x0BD0;
pub const GL_UNSIGNED_BYTE: GLenum = 0x1401;
pub const GL_UNSIGNED_SHORT: GLenum = 0x1403;
pub const GL_FLOAT: GLenum = 0x1406;
pub const GL_RGBA: GLenum = 0x1908;
pub const GL_VENDOR: GLenum = 0x1F00;
pub const GL_RENDERER: GLenum = 0x1F01;
pub const GL_VERSION: GLenum = 0x1F02;
pub const GL_COMPILE: GLenum = 0x1300;
pub const GL_VERTEX_ARRAY: GLenum = 0x8074;
pub const GL_ARRAY_BUFFER: GLenum = 0x8892;
pub const GL_DYNAMIC_DRAW: GLenum = 0x88E8;
pub const GL_DEPTH_BUFFER_BIT: GLbitfield = 0x0000_0100;
pub const GL_COLOR_BUFFER_BIT: GLbitfield = 0x0000_4000;

// Registry / Security / SetupAPI constants
pub const HKEY_LOCAL_MACHINE: HKEY = 0x8000_0002usize as HKEY;
pub const KEY_QUERY_VALUE: REGSAM = 0x0001;
pub const KEY_SET_VALUE: REGSAM = 0x0002;
pub const KEY_CREATE_SUB_KEY: REGSAM = 0x0004;
pub const KEY_READ: REGSAM = 0x20019;
pub const KEY_WRITE: REGSAM = 0x20006;
pub const KEY_WOW64_64KEY: REGSAM = 0x0100;
pub const REG_SZ: DWORD = 1;
pub const REG_BINARY: DWORD = 3;
pub const REG_DWORD: DWORD = 4;
pub const REG_MULTI_SZ: DWORD = 7;
pub const REG_OPTION_NON_VOLATILE: DWORD = 0;

pub const DIGCF_PRESENT: DWORD = 0x0000_0002;
pub const SPDRP_HARDWAREID: DWORD = 0x0000_0001;
pub const DICS_FLAG_GLOBAL: DWORD = 0x0000_0001;
pub const DIREG_DRV: DWORD = 0x0000_0002;

pub const SE_FILE_OBJECT: DWORD = 1;
pub const OWNER_SECURITY_INFORMATION: DWORD = 0x0000_0001;
pub const DACL_SECURITY_INFORMATION: DWORD = 0x0000_0004;
pub const ACL_SIZE_INFO_CLASS: DWORD = 2;
pub const ACCESS_ALLOWED_ACE_TYPE: BYTE = 0;
pub const SECURITY_MAX_SID_SIZE: DWORD = 68;
pub const WIN_LOCAL_SYSTEM_SID: DWORD = 22;
pub const WIN_BUILTIN_ADMINISTRATORS_SID: DWORD = 26;
pub const FILE_WRITE_DATA: DWORD = 0x0002;
pub const FILE_APPEND_DATA: DWORD = 0x0004;
pub const FILE_WRITE_EA: DWORD = 0x0010;
pub const FILE_DELETE_CHILD: DWORD = 0x0040;
pub const FILE_WRITE_ATTRIBUTES: DWORD = 0x0100;
pub const DELETE_RIGHT: DWORD = 0x0001_0000;
pub const WRITE_DAC: DWORD = 0x0004_0000;
pub const WRITE_OWNER: DWORD = 0x0008_0000;
pub const GENERIC_ALL: DWORD = 0x1000_0000;
pub const CSIDL_PROGRAM_FILES: INT = 0x0026;
pub const CSIDL_PROGRAM_FILESX86: INT = 0x002A;
pub const SHGFP_TYPE_CURRENT: DWORD = 0;

// COM constants
pub const COINIT_APARTMENTTHREADED: DWORD = 0x2;
pub const CLSCTX_INPROC_SERVER: DWORD = 0x1;

// Native OpenGL Lifecycle ABI (matches windows_runtime_lifecycle.hpp)
pub const QL_OPENGL_RUNTIME_ABI: DWORD = 1;
pub const QL_OPENGL_RUNTIME_INITIALIZED: DWORD = 1;
pub const QL_OPENGL_RUNTIME_SCREEN: DWORD = 2;
pub const QL_OPENGL_RUNTIME_CONTEXTS: DWORD = 4;
pub const QL_OPENGL_RUNTIME_RESET_STATUS_VALID: DWORD = 8;

// Vulkan constants
pub const VK_SUCCESS: i32 = 0;
pub const VK_FALSE: u32 = 0;
pub const VK_UUID_SIZE: usize = 16;
pub const VK_LUID_SIZE: usize = 8;
pub const VK_MAX_PHYSICAL_DEVICE_NAME_SIZE: usize = 256;
pub const VK_STRUCTURE_TYPE_APPLICATION_INFO: u32 = 0;
pub const VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO: u32 = 1;
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2: u32 = 1000059001;
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ID_PROPERTIES: u32 = 1000071004;
pub const VK_PHYSICAL_DEVICE_TYPE_CPU: u32 = 4;
pub const VK_API_VERSION_1_1: u32 = (1 << 22) | (1 << 12);

#[inline]
pub const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

#[inline]
pub const fn get_r_value(color: COLORREF) -> u8 {
    (color & 0xFF) as u8
}

#[inline]
pub const fn get_g_value(color: COLORREF) -> u8 {
    ((color >> 8) & 0xFF) as u8
}

#[inline]
pub const fn get_b_value(color: COLORREF) -> u8 {
    ((color >> 16) & 0xFF) as u8
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

pub const GUID_DEVCLASS_DISPLAY: GUID = GUID {
    data1: 0x4d36_e968,
    data2: 0xe325,
    data3: 0x11ce,
    data4: [0xbf, 0xc1, 0x08, 0x00, 0x2b, 0xe1, 0x03, 0x18],
};

pub const CLSID_SHELL_LINK: GUID = GUID {
    data1: 0x0002_1401,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

pub const IID_ISHELL_LINK_W: GUID = GUID {
    data1: 0x0002_14F9,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

pub const IID_IPERSIST_FILE: GUID = GUID {
    data1: 0x0000_010B,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FILETIME {
    pub dwLowDateTime: DWORD,
    pub dwHighDateTime: DWORD,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct BY_HANDLE_FILE_INFORMATION {
    pub dwFileAttributes: DWORD,
    pub ftCreationTime: FILETIME,
    pub ftLastAccessTime: FILETIME,
    pub ftLastWriteTime: FILETIME,
    pub dwVolumeSerialNumber: DWORD,
    pub nFileSizeHigh: DWORD,
    pub nFileSizeLow: DWORD,
    pub nNumberOfLinks: DWORD,
    pub nFileIndexHigh: DWORD,
    pub nFileIndexLow: DWORD,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct USEROBJECTFLAGS {
    pub fInherit: BOOL,
    pub fReserved: BOOL,
    pub dwFlags: DWORD,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SECURITY_ATTRIBUTES {
    pub nLength: DWORD,
    pub lpSecurityDescriptor: *mut c_void,
    pub bInheritHandle: BOOL,
}

impl Default for SECURITY_ATTRIBUTES {
    fn default() -> Self {
        Self {
            nLength: std::mem::size_of::<Self>() as DWORD,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: FALSE,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct STARTUPINFOW {
    pub cb: DWORD,
    pub lpReserved: *mut u16,
    pub lpDesktop: *mut u16,
    pub lpTitle: *mut u16,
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
    pub lpReserved2: *mut BYTE,
    pub hStdInput: HANDLE,
    pub hStdOutput: HANDLE,
    pub hStdError: HANDLE,
}

impl Default for STARTUPINFOW {
    fn default() -> Self {
        // SAFETY: All-zero representation is valid for Win32 STARTUPINFOW.
        let mut s: Self = unsafe { std::mem::zeroed() };
        s.cb = std::mem::size_of::<Self>() as DWORD;
        s
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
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
    pub lpReserved2: *mut BYTE,
    pub hStdInput: HANDLE,
    pub hStdOutput: HANDLE,
    pub hStdError: HANDLE,
}

impl Default for STARTUPINFOA {
    fn default() -> Self {
        // SAFETY: All-zero representation is valid for Win32 STARTUPINFOA.
        let mut s: Self = unsafe { std::mem::zeroed() };
        s.cb = std::mem::size_of::<Self>() as DWORD;
        s
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct STARTUPINFOEXW {
    pub StartupInfo: STARTUPINFOW,
    pub lpAttributeList: LPPROC_THREAD_ATTRIBUTE_LIST,
}

impl Default for STARTUPINFOEXW {
    fn default() -> Self {
        let mut s = Self {
            StartupInfo: STARTUPINFOW::default(),
            lpAttributeList: std::ptr::null_mut(),
        };
        s.StartupInfo.cb = std::mem::size_of::<Self>() as DWORD;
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
        Self {
            hProcess: std::ptr::null_mut(),
            hThread: std::ptr::null_mut(),
            dwProcessId: 0,
            dwThreadId: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct POINT {
    pub x: LONG,
    pub y: LONG,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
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
        // SAFETY: All-zero representation is valid for Win32 MSG.
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WNDCLASSW {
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
}

impl Default for WNDCLASSW {
    fn default() -> Self {
        // SAFETY: All-zero representation is valid for Win32 WNDCLASSW.
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WNDCLASSA {
    pub style: UINT,
    pub lpfnWndProc: Option<WNDPROC>,
    pub cbClsExtra: INT,
    pub cbWndExtra: INT,
    pub hInstance: HINSTANCE,
    pub hIcon: HICON,
    pub hCursor: HCURSOR,
    pub hbrBackground: HBRUSH,
    pub lpszMenuName: *const u8,
    pub lpszClassName: *const u8,
}

impl Default for WNDCLASSA {
    fn default() -> Self {
        // SAFETY: All-zero representation is valid for Win32 WNDCLASSA.
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PIXELFORMATDESCRIPTOR {
    pub nSize: WORD,
    pub nVersion: WORD,
    pub dwFlags: DWORD,
    pub iPixelType: BYTE,
    pub cColorBits: BYTE,
    pub cRedBits: BYTE,
    pub cRedShift: BYTE,
    pub cGreenBits: BYTE,
    pub cGreenShift: BYTE,
    pub cBlueBits: BYTE,
    pub cBlueShift: BYTE,
    pub cAlphaBits: BYTE,
    pub cAlphaShift: BYTE,
    pub cAccumBits: BYTE,
    pub cAccumRedBits: BYTE,
    pub cAccumGreenBits: BYTE,
    pub cAccumBlueBits: BYTE,
    pub cAccumAlphaBits: BYTE,
    pub cDepthBits: BYTE,
    pub cStencilBits: BYTE,
    pub cAuxBuffers: BYTE,
    pub iLayerType: BYTE,
    pub bReserved: BYTE,
    pub dwLayerMask: DWORD,
    pub dwVisibleMask: DWORD,
    pub dwDamageMask: DWORD,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct QemuLightningOpenGLStatus {
    pub size: DWORD,
    pub abi: DWORD,
    pub flags: DWORD,
    pub generation: DWORD,
    pub graphics_reset_status: DWORD,
    pub tracked_thread_hooks: DWORD,
    pub reserved: [DWORD; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SP_DEVINFO_DATA {
    pub cbSize: DWORD,
    pub ClassGuid: GUID,
    pub DevInst: DWORD,
    pub Reserved: usize,
}

impl Default for SP_DEVINFO_DATA {
    fn default() -> Self {
        Self {
            cbSize: std::mem::size_of::<Self>() as DWORD,
            ClassGuid: GUID::default(),
            DevInst: 0,
            Reserved: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ACL_SIZE_INFORMATION {
    pub AceCount: DWORD,
    pub AclBytesInUse: DWORD,
    pub AclBytesFree: DWORD,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ACE_HEADER {
    pub AceType: BYTE,
    pub AceFlags: BYTE,
    pub AceSize: WORD,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ACCESS_ALLOWED_ACE {
    pub Header: ACE_HEADER,
    pub Mask: ACCESS_MASK,
    pub SidStart: DWORD,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SID_IDENTIFIER_AUTHORITY {
    pub Value: [BYTE; 6],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PROCESSENTRY32W {
    pub dwSize: DWORD,
    pub cntUsage: DWORD,
    pub th32ProcessID: DWORD,
    pub th32DefaultHeapID: usize,
    pub th32ModuleID: DWORD,
    pub cntThreads: DWORD,
    pub th32ParentProcessID: DWORD,
    pub pcPriClassBase: LONG,
    pub dwFlags: DWORD,
    pub szExeFile: [u16; MAX_PATH],
}

impl Default for PROCESSENTRY32W {
    fn default() -> Self {
        // SAFETY: All-zero representation is valid for PROCESSENTRY32W.
        let mut s: Self = unsafe { std::mem::zeroed() };
        s.dwSize = std::mem::size_of::<Self>() as DWORD;
        s
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MODULEENTRY32W {
    pub dwSize: DWORD,
    pub th32ModuleID: DWORD,
    pub th32ProcessID: DWORD,
    pub GlblcntUsage: DWORD,
    pub ProccntUsage: DWORD,
    pub modBaseAddr: *mut BYTE,
    pub modBaseSize: DWORD,
    pub hModule: HMODULE,
    pub szModule: [u16; 256],
    pub szExePath: [u16; MAX_PATH],
}

impl Default for MODULEENTRY32W {
    fn default() -> Self {
        // SAFETY: All-zero representation is valid for MODULEENTRY32W.
        let mut s: Self = unsafe { std::mem::zeroed() };
        s.dwSize = std::mem::size_of::<Self>() as DWORD;
        s
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct THREADENTRY32 {
    pub dwSize: DWORD,
    pub cntUsage: DWORD,
    pub th32ThreadID: DWORD,
    pub th32OwnerProcessID: DWORD,
    pub tpBasePri: LONG,
    pub tpDeltaPri: LONG,
    pub dwFlags: DWORD,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PROCESS_MEMORY_COUNTERS {
    pub cb: DWORD,
    pub PageFaultCount: DWORD,
    pub PeakWorkingSetSize: usize,
    pub WorkingSetSize: usize,
    pub QuotaPeakPagedPoolUsage: usize,
    pub QuotaPagedPoolUsage: usize,
    pub QuotaPeakNonPagedPoolUsage: usize,
    pub QuotaNonPagedPoolUsage: usize,
    pub PagefileUsage: usize,
    pub PeakPagefileUsage: usize,
}

// AMD64 CONTEXT (1232 bytes, 16-byte aligned) and x86 CONTEXT (716 bytes)
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct AMD64_CONTEXT {
    pub P1Home: u64,
    pub P2Home: u64,
    pub P3Home: u64,
    pub P4Home: u64,
    pub P5Home: u64,
    pub P6Home: u64,
    pub ContextFlags: DWORD,
    pub MxCsr: DWORD,
    pub SegCs: WORD,
    pub SegDs: WORD,
    pub SegEs: WORD,
    pub SegFs: WORD,
    pub SegGs: WORD,
    pub SegSs: WORD,
    pub EFlags: DWORD,
    pub Dr0: u64,
    pub Dr1: u64,
    pub Dr2: u64,
    pub Dr3: u64,
    pub Dr6: u64,
    pub Dr7: u64,
    pub Rax: u64,
    pub Rcx: u64,
    pub Rdx: u64,
    pub Rbx: u64,
    pub Rsp: u64,
    pub Rbp: u64,
    pub Rsi: u64,
    pub Rdi: u64,
    pub R8: u64,
    pub R9: u64,
    pub R10: u64,
    pub R11: u64,
    pub R12: u64,
    pub R13: u64,
    pub R14: u64,
    pub R15: u64,
    pub Rip: u64,
    pub _rest: [u8; 1232 - 256],
}

impl Default for AMD64_CONTEXT {
    fn default() -> Self {
        // SAFETY: All-zero representation is valid for AMD64_CONTEXT.
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct X86_CONTEXT {
    pub ContextFlags: DWORD,
    pub Dr0: DWORD,
    pub Dr1: DWORD,
    pub Dr2: DWORD,
    pub Dr3: DWORD,
    pub Dr6: DWORD,
    pub Dr7: DWORD,
    pub FloatSave: [u8; 112],
    pub SegGs: DWORD,
    pub SegFs: DWORD,
    pub SegEs: DWORD,
    pub SegDs: DWORD,
    pub Edi: DWORD,
    pub Esi: DWORD,
    pub Ebx: DWORD,
    pub Edx: DWORD,
    pub Ecx: DWORD,
    pub Eax: DWORD,
    pub Ebp: DWORD,
    pub Eip: DWORD,
    pub SegCs: DWORD,
    pub EFlags: DWORD,
    pub Esp: DWORD,
    pub SegSs: DWORD,
    pub ExtendedRegisters: [u8; 512],
}

impl Default for X86_CONTEXT {
    fn default() -> Self {
        // SAFETY: All-zero representation is valid for X86_CONTEXT.
        unsafe { std::mem::zeroed() }
    }
}

// COM vtables (IShellLinkW & IPersistFile)
#[repr(C)]
pub struct IShellLinkW {
    pub lpVtbl: *const IShellLinkWVtbl,
}

#[repr(C)]
pub struct IShellLinkWVtbl {
    pub QueryInterface: unsafe extern "system" fn(*mut IShellLinkW, *const GUID, *mut *mut c_void) -> HRESULT,
    pub AddRef: unsafe extern "system" fn(*mut IShellLinkW) -> ULONG,
    pub Release: unsafe extern "system" fn(*mut IShellLinkW) -> ULONG,
    pub GetPath: *const c_void,
    pub GetIDList: *const c_void,
    pub SetIDList: *const c_void,
    pub GetDescription: *const c_void,
    pub SetDescription: unsafe extern "system" fn(*mut IShellLinkW, *const u16) -> HRESULT,
    pub GetWorkingDirectory: *const c_void,
    pub SetWorkingDirectory: unsafe extern "system" fn(*mut IShellLinkW, *const u16) -> HRESULT,
    pub GetArguments: *const c_void,
    pub SetArguments: unsafe extern "system" fn(*mut IShellLinkW, *const u16) -> HRESULT,
    pub GetHotkey: *const c_void,
    pub SetHotkey: *const c_void,
    pub GetShowCmd: *const c_void,
    pub SetShowCmd: *const c_void,
    pub GetIconLocation: *const c_void,
    pub SetIconLocation: unsafe extern "system" fn(*mut IShellLinkW, *const u16, INT) -> HRESULT,
    pub SetRelativePath: *const c_void,
    pub Resolve: *const c_void,
    pub SetPath: unsafe extern "system" fn(*mut IShellLinkW, *const u16) -> HRESULT,
}

#[repr(C)]
pub struct IPersistFile {
    pub lpVtbl: *const IPersistFileVtbl,
}

#[repr(C)]
pub struct IPersistFileVtbl {
    pub QueryInterface: unsafe extern "system" fn(*mut IPersistFile, *const GUID, *mut *mut c_void) -> HRESULT,
    pub AddRef: unsafe extern "system" fn(*mut IPersistFile) -> ULONG,
    pub Release: unsafe extern "system" fn(*mut IPersistFile) -> ULONG,
    pub GetClassID: *const c_void,
    pub IsDirty: *const c_void,
    pub Load: *const c_void,
    pub Save: unsafe extern "system" fn(*mut IPersistFile, *const u16, BOOL) -> HRESULT,
    pub SaveCompleted: *const c_void,
    pub GetCurFile: *const c_void,
}

// Vulkan structs for reactos_vulkan_probe
pub type VkInstance = *mut c_void;
pub type VkPhysicalDevice = *mut c_void;
pub type VkResult = i32;
pub type PFN_vkVoidFunction = Option<unsafe extern "system" fn()>;
pub type PFN_vkGetInstanceProcAddr = unsafe extern "system" fn(VkInstance, *const u8) -> PFN_vkVoidFunction;
pub type PFN_vkCreateInstance = unsafe extern "system" fn(*const VkInstanceCreateInfo, *const c_void, *mut VkInstance) -> VkResult;
pub type PFN_vkDestroyInstance = unsafe extern "system" fn(VkInstance, *const c_void);
pub type PFN_vkEnumeratePhysicalDevices = unsafe extern "system" fn(VkInstance, *mut u32, *mut VkPhysicalDevice) -> VkResult;
pub type PFN_vkGetPhysicalDeviceProperties2 = unsafe extern "system" fn(VkPhysicalDevice, *mut VkPhysicalDeviceProperties2);

#[repr(C)]
pub struct VkApplicationInfo {
    pub sType: u32,
    pub pNext: *const c_void,
    pub pApplicationName: *const u8,
    pub applicationVersion: u32,
    pub pEngineName: *const u8,
    pub engineVersion: u32,
    pub apiVersion: u32,
}

#[repr(C)]
pub struct VkInstanceCreateInfo {
    pub sType: u32,
    pub pNext: *const c_void,
    pub flags: u32,
    pub pApplicationInfo: *const VkApplicationInfo,
    pub enabledLayerCount: u32,
    pub ppEnabledLayerNames: *const *const u8,
    pub enabledExtensionCount: u32,
    pub ppEnabledExtensionNames: *const *const u8,
}

#[repr(C, align(8))]
#[derive(Clone, Copy)]
pub struct VkPhysicalDeviceLimitsOpaque {
    pub _bytes: [u8; 504],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VkPhysicalDeviceSparseProperties {
    pub residencyStandard2DBlockShape: u32,
    pub residencyStandard2DMultisampleBlockShape: u32,
    pub residencyStandard3DBlockShape: u32,
    pub residencyAlignedMipSize: u32,
    pub residencyNonResidentStrict: u32,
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
    pub limits: VkPhysicalDeviceLimitsOpaque,
    pub sparseProperties: VkPhysicalDeviceSparseProperties,
}

#[repr(C)]
pub struct VkPhysicalDeviceProperties2 {
    pub sType: u32,
    pub pNext: *mut c_void,
    pub properties: VkPhysicalDeviceProperties,
}

#[repr(C)]
pub struct VkPhysicalDeviceIDProperties {
    pub sType: u32,
    pub pNext: *mut c_void,
    pub deviceUUID: [u8; VK_UUID_SIZE],
    pub driverUUID: [u8; VK_UUID_SIZE],
    pub deviceLUID: [u8; VK_LUID_SIZE],
    pub deviceNodeMask: u32,
    pub deviceLUIDValid: u32,
}

// Helper for UTF-16 NUL-terminated conversion
pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn from_wide_slice(slice: &[u16]) -> String {
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..end])
}

#[cfg(windows)]
pub mod sys {
    use super::*;

    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetLastError() -> DWORD;
        pub fn SetLastError(dwErrCode: DWORD);
        pub fn CloseHandle(hObject: HANDLE) -> BOOL;
        pub fn GetCurrentProcess() -> HANDLE;
        pub fn GetCurrentProcessId() -> DWORD;
        pub fn GetTickCount() -> DWORD;
        pub fn QueryPerformanceFrequency(lpFrequency: *mut i64) -> BOOL;
        pub fn QueryPerformanceCounter(lpPerformanceCount: *mut i64) -> BOOL;
        pub fn Sleep(dwMilliseconds: DWORD);
        pub fn OutputDebugStringA(lpOutputString: *const u8);
        pub fn GetModuleHandleW(lpModuleName: *const u16) -> HMODULE;
        pub fn GetModuleHandleA(lpModuleName: *const u8) -> HMODULE;
        pub fn GetModuleHandleExW(dwFlags: DWORD, lpModuleName: *const u16, phModule: *mut HMODULE) -> BOOL;
        pub fn GetModuleFileNameW(hModule: HMODULE, lpFilename: *mut u16, nSize: DWORD) -> DWORD;
        pub fn GetModuleFileNameA(hModule: HMODULE, lpFilename: *mut u8, nSize: DWORD) -> DWORD;
        pub fn LoadLibraryExW(lpLibFileName: *const u16, hFile: HANDLE, dwFlags: DWORD) -> HMODULE;
        pub fn LoadLibraryW(lpLibFileName: *const u16) -> HMODULE;
        pub fn LoadLibraryA(lpLibFileName: *const u8) -> HMODULE;
        pub fn FreeLibrary(hLibModule: HMODULE) -> BOOL;
        pub fn GetProcAddress(hModule: HMODULE, lpProcName: *const u8) -> FARPROC;
        pub fn GetFileAttributesW(lpFileName: *const u16) -> DWORD;
        pub fn SetEnvironmentVariableW(lpName: *const u16, lpValue: *const u16) -> BOOL;
        pub fn GetEnvironmentVariableW(lpName: *const u16, lpBuffer: *mut u16, nSize: DWORD) -> DWORD;
        pub fn CreateFileW(
            lpFileName: *const u16,
            dwDesiredAccess: DWORD,
            dwShareMode: DWORD,
            lpSecurityAttributes: *const SECURITY_ATTRIBUTES,
            dwCreationDisposition: DWORD,
            dwFlagsAndAttributes: DWORD,
            hTemplateFile: HANDLE,
        ) -> HANDLE;
        pub fn ReadFile(
            hFile: HANDLE,
            lpBuffer: *mut c_void,
            nNumberOfBytesToRead: DWORD,
            lpNumberOfBytesRead: *mut DWORD,
            lpOverlapped: *mut c_void,
        ) -> BOOL;
        pub fn WriteFile(
            hFile: HANDLE,
            lpBuffer: *const c_void,
            nNumberOfBytesToWrite: DWORD,
            lpNumberOfBytesWritten: *mut DWORD,
            lpOverlapped: *mut c_void,
        ) -> BOOL;
        pub fn FlushFileBuffers(hFile: HANDLE) -> BOOL;
        pub fn SetFilePointer(
            hFile: HANDLE,
            lDistanceToMove: LONG,
            lpDistanceToMoveHigh: *mut LONG,
            dwMoveMethod: DWORD,
        ) -> DWORD;
        pub fn GetFileType(hFile: HANDLE) -> DWORD;
        pub fn GetFileInformationByHandle(hFile: HANDLE, lpInfo: *mut BY_HANDLE_FILE_INFORMATION) -> BOOL;
        pub fn GetFileSizeEx(hFile: HANDLE, lpFileSize: *mut i64) -> BOOL;
        pub fn GetFinalPathNameByHandleW(hFile: HANDLE, lpszFilePath: *mut u16, cchFilePath: DWORD, dwFlags: DWORD) -> DWORD;
        pub fn GetWindowsDirectoryW(lpBuffer: *mut u16, uSize: UINT) -> UINT;
        pub fn DeleteFileW(lpFileName: *const u16) -> BOOL;
        pub fn CopyFileW(lpExistingFileName: *const u16, lpNewFileName: *const u16, bFailIfExists: BOOL) -> BOOL;
        pub fn MoveFileExW(lpExistingFileName: *const u16, lpNewFileName: *const u16, dwFlags: DWORD) -> BOOL;
        pub fn GetStdHandle(nStdHandle: DWORD) -> HANDLE;
        pub fn DuplicateHandle(
            hSourceProcessHandle: HANDLE,
            hSourceHandle: HANDLE,
            hTargetProcessHandle: HANDLE,
            lpTargetHandle: *mut HANDLE,
            dwDesiredAccess: DWORD,
            bInheritHandle: BOOL,
            dwOptions: DWORD,
        ) -> BOOL;
        pub fn SetHandleInformation(hObject: HANDLE, dwMask: DWORD, dwFlags: DWORD) -> BOOL;
        pub fn CreateProcessW(
            lpApplicationName: *const u16,
            lpCommandLine: *mut u16,
            lpProcessAttributes: *const SECURITY_ATTRIBUTES,
            lpThreadAttributes: *const SECURITY_ATTRIBUTES,
            bInheritHandles: BOOL,
            dwCreationFlags: DWORD,
            lpEnvironment: *mut c_void,
            lpCurrentDirectory: *const u16,
            lpStartupInfo: *const STARTUPINFOW,
            lpProcessInformation: *mut PROCESS_INFORMATION,
        ) -> BOOL;
        pub fn CreateProcessA(
            lpApplicationName: *const u8,
            lpCommandLine: *mut u8,
            lpProcessAttributes: *const SECURITY_ATTRIBUTES,
            lpThreadAttributes: *const SECURITY_ATTRIBUTES,
            bInheritHandles: BOOL,
            dwCreationFlags: DWORD,
            lpEnvironment: *mut c_void,
            lpCurrentDirectory: *const u8,
            lpStartupInfo: *const STARTUPINFOA,
            lpProcessInformation: *mut PROCESS_INFORMATION,
        ) -> BOOL;
        pub fn WaitForSingleObject(hHandle: HANDLE, dwMilliseconds: DWORD) -> DWORD;
        pub fn GetExitCodeProcess(hProcess: HANDLE, lpExitCode: *mut DWORD) -> BOOL;
        pub fn TerminateProcess(hProcess: HANDLE, uExitCode: UINT) -> BOOL;
        pub fn CreateMutexW(lpMutexAttributes: *const SECURITY_ATTRIBUTES, bInitialOwner: BOOL, lpName: *const u16) -> HANDLE;
        pub fn ReleaseMutex(hMutex: HANDLE) -> BOOL;
        pub fn LocalFree(hMem: *mut c_void) -> *mut c_void;
        pub fn InitializeProcThreadAttributeList(
            lpAttributeList: LPPROC_THREAD_ATTRIBUTE_LIST,
            dwAttributeCount: DWORD,
            dwFlags: DWORD,
            lpSize: *mut usize,
        ) -> BOOL;
        pub fn UpdateProcThreadAttribute(
            lpAttributeList: LPPROC_THREAD_ATTRIBUTE_LIST,
            dwFlags: DWORD,
            Attribute: usize,
            lpValue: *mut c_void,
            cbSize: usize,
            lpPreviousValue: *mut c_void,
            lpReturnSize: *mut usize,
        ) -> BOOL;
        pub fn DeleteProcThreadAttributeList(lpAttributeList: LPPROC_THREAD_ATTRIBUTE_LIST);
        pub fn CreateToolhelp32Snapshot(dwFlags: DWORD, th32ProcessID: DWORD) -> HANDLE;
        pub fn Process32FirstW(hSnapshot: HANDLE, lppe: *mut PROCESSENTRY32W) -> BOOL;
        pub fn Process32NextW(hSnapshot: HANDLE, lppe: *mut PROCESSENTRY32W) -> BOOL;
        pub fn Module32FirstW(hSnapshot: HANDLE, lpme: *mut MODULEENTRY32W) -> BOOL;
        pub fn Module32NextW(hSnapshot: HANDLE, lpme: *mut MODULEENTRY32W) -> BOOL;
        pub fn Thread32First(hSnapshot: HANDLE, lpte: *mut THREADENTRY32) -> BOOL;
        pub fn Thread32Next(hSnapshot: HANDLE, lpte: *mut THREADENTRY32) -> BOOL;
        pub fn OpenProcess(dwDesiredAccess: DWORD, bInheritHandle: BOOL, dwProcessId: DWORD) -> HANDLE;
        pub fn OpenThread(dwDesiredAccess: DWORD, bInheritHandle: BOOL, dwThreadId: DWORD) -> HANDLE;
        pub fn SuspendThread(hThread: HANDLE) -> DWORD;
        pub fn ResumeThread(hThread: HANDLE) -> DWORD;
        pub fn GetThreadContext(hThread: HANDLE, lpContext: *mut c_void) -> BOOL;
        pub fn ReadProcessMemory(
            hProcess: HANDLE,
            lpBaseAddress: *const c_void,
            lpBuffer: *mut c_void,
            nSize: usize,
            lpNumberOfBytesRead: *mut usize,
        ) -> BOOL;
    }

    #[link(name = "user32")]
    extern "system" {
        pub fn GetProcessWindowStation() -> HWINSTA;
        pub fn GetUserObjectInformationW(
            hObj: HANDLE,
            nIndex: INT,
            pvInfo: *mut c_void,
            nLength: DWORD,
            lpnLengthNeeded: *mut DWORD,
        ) -> BOOL;
        pub fn DefWindowProcW(hwnd: HWND, msg: UINT, wp: WPARAM, lp: LPARAM) -> LRESULT;
        pub fn DefWindowProcA(hwnd: HWND, msg: UINT, wp: WPARAM, lp: LPARAM) -> LRESULT;
        pub fn RegisterClassW(lpWndClass: *const WNDCLASSW) -> ATOM;
        pub fn RegisterClassA(lpWndClass: *const WNDCLASSA) -> ATOM;
        pub fn UnregisterClassW(lpClassName: *const u16, hInstance: HINSTANCE) -> BOOL;
        pub fn CreateWindowExW(
            dwExStyle: DWORD,
            lpClassName: *const u16,
            lpWindowName: *const u16,
            dwStyle: DWORD,
            X: INT,
            Y: INT,
            nWidth: INT,
            nHeight: INT,
            hWndParent: HWND,
            hMenu: HANDLE,
            hInstance: HINSTANCE,
            lpParam: *mut c_void,
        ) -> HWND;
        pub fn CreateWindowExA(
            dwExStyle: DWORD,
            lpClassName: *const u8,
            lpWindowName: *const u8,
            dwStyle: DWORD,
            X: INT,
            Y: INT,
            nWidth: INT,
            nHeight: INT,
            hWndParent: HWND,
            hMenu: HANDLE,
            hInstance: HINSTANCE,
            lpParam: *mut c_void,
        ) -> HWND;
        pub fn DestroyWindow(hWnd: HWND) -> BOOL;
        pub fn IsWindow(hWnd: HWND) -> BOOL;
        pub fn IsWindowVisible(hWnd: HWND) -> BOOL;
        pub fn IsIconic(hWnd: HWND) -> BOOL;
        pub fn AdjustWindowRect(lpRect: *mut RECT, dwStyle: DWORD, bMenu: BOOL) -> BOOL;
        pub fn GetClientRect(hWnd: HWND, lpRect: *mut RECT) -> BOOL;
        pub fn ClientToScreen(hWnd: HWND, lpPoint: *mut POINT) -> BOOL;
        pub fn WindowFromPoint(Point: POINT) -> HWND;
        pub fn GetClassNameW(hWnd: HWND, lpClassName: *mut u16, nMaxCount: INT) -> INT;
        pub fn GetWindowLongW(hWnd: HWND, nIndex: INT) -> LONG;
        pub fn GetSystemMetrics(nIndex: INT) -> INT;
        pub fn SetWindowPos(hWnd: HWND, hWndInsertAfter: HWND, X: INT, Y: INT, cx: INT, cy: INT, uFlags: UINT) -> BOOL;
        pub fn ShowWindow(hWnd: HWND, nCmdShow: INT) -> BOOL;
        pub fn ShowWindowAsync(hWnd: HWND, nCmdShow: INT) -> BOOL;
        pub fn SetForegroundWindow(hWnd: HWND) -> BOOL;
        pub fn UpdateWindow(hWnd: HWND) -> BOOL;
        pub fn GetDC(hWnd: HWND) -> HDC;
        pub fn ReleaseDC(hWnd: HWND, hDC: HDC) -> INT;
        pub fn PeekMessageW(lpMsg: *mut MSG, hWnd: HWND, wMsgFilterMin: UINT, wMsgFilterMax: UINT, wRemoveMsg: UINT) -> BOOL;
        pub fn PeekMessageA(lpMsg: *mut MSG, hWnd: HWND, wMsgFilterMin: UINT, wMsgFilterMax: UINT, wRemoveMsg: UINT) -> BOOL;
        pub fn TranslateMessage(lpMsg: *const MSG) -> BOOL;
        pub fn DispatchMessageW(lpMsg: *const MSG) -> LRESULT;
        pub fn DispatchMessageA(lpMsg: *const MSG) -> LRESULT;
        pub fn PostMessageW(hWnd: HWND, Msg: UINT, wParam: WPARAM, lParam: LPARAM) -> BOOL;
        pub fn EnumWindows(lpEnumFunc: WNDENUMPROC, lParam: LPARAM) -> BOOL;
        pub fn GetWindowThreadProcessId(hWnd: HWND, lpdwProcessId: *mut DWORD) -> DWORD;
        pub fn GetWindow(hWnd: HWND, uCmd: UINT) -> HWND;
        pub fn GetWindowTextW(hWnd: HWND, lpString: *mut u16, nMaxCount: INT) -> INT;
        pub fn WaitForInputIdle(hProcess: HANDLE, dwMilliseconds: DWORD) -> DWORD;
    }

    #[link(name = "gdi32")]
    extern "system" {
        pub fn GdiFlush() -> BOOL;
        pub fn GetPixel(hdc: HDC, x: INT, y: INT) -> COLORREF;
        pub fn ChoosePixelFormat(hdc: HDC, ppfd: *const PIXELFORMATDESCRIPTOR) -> INT;
        pub fn SetPixelFormat(hdc: HDC, format: INT, ppfd: *const PIXELFORMATDESCRIPTOR) -> BOOL;
        pub fn SwapBuffers(hdc: HDC) -> BOOL;
    }

    #[link(name = "advapi32")]
    extern "system" {
        pub fn RegOpenKeyExW(hKey: HKEY, lpSubKey: *const u16, ulOptions: DWORD, samDesired: REGSAM, phkResult: *mut HKEY) -> LSTATUS;
        pub fn RegCreateKeyExW(
            hKey: HKEY,
            lpSubKey: *const u16,
            Reserved: DWORD,
            lpClass: *mut u16,
            dwOptions: DWORD,
            samDesired: REGSAM,
            lpSecurityAttributes: *const SECURITY_ATTRIBUTES,
            phkResult: *mut HKEY,
            lpdwDisposition: *mut DWORD,
        ) -> LSTATUS;
        pub fn RegCloseKey(hKey: HKEY) -> LSTATUS;
        pub fn RegQueryValueExW(
            hKey: HKEY,
            lpValueName: *const u16,
            lpReserved: *mut DWORD,
            lpType: *mut DWORD,
            lpData: *mut BYTE,
            lpcbData: *mut DWORD,
        ) -> LSTATUS;
        pub fn RegSetValueExW(
            hKey: HKEY,
            lpValueName: *const u16,
            Reserved: DWORD,
            dwType: DWORD,
            lpData: *const BYTE,
            cbData: DWORD,
        ) -> LSTATUS;
        pub fn RegDeleteValueW(hKey: HKEY, lpValueName: *const u16) -> LSTATUS;
        pub fn RegFlushKey(hKey: HKEY) -> LSTATUS;
        pub fn GetSecurityInfo(
            handle: HANDLE,
            ObjectType: DWORD,
            SecurityInfo: DWORD,
            ppsidOwner: *mut PSID,
            ppsidGroup: *mut PSID,
            ppDacl: *mut PACL,
            ppSacl: *mut PACL,
            ppSecurityDescriptor: *mut PSECURITY_DESCRIPTOR,
        ) -> DWORD;
        pub fn CreateWellKnownSid(WellKnownSidType: DWORD, DomainSid: PSID, pSid: PSID, cbSid: *mut DWORD) -> BOOL;
        pub fn AllocateAndInitializeSid(
            pIdentifierAuthority: *const SID_IDENTIFIER_AUTHORITY,
            nSubAuthorityCount: BYTE,
            nSubAuthority0: DWORD,
            nSubAuthority1: DWORD,
            nSubAuthority2: DWORD,
            nSubAuthority3: DWORD,
            nSubAuthority4: DWORD,
            nSubAuthority5: DWORD,
            nSubAuthority6: DWORD,
            nSubAuthority7: DWORD,
            pSid: *mut PSID,
        ) -> BOOL;
        pub fn FreeSid(pSid: PSID) -> *mut c_void;
        pub fn EqualSid(pSid1: PSID, pSid2: PSID) -> BOOL;
        pub fn GetAclInformation(pAcl: PACL, pAclInformation: *mut c_void, nAclInformationLength: DWORD, dwAclInformationClass: DWORD) -> BOOL;
        pub fn GetAce(pAcl: PACL, dwAceIndex: DWORD, pAce: *mut *mut c_void) -> BOOL;
    }

    #[link(name = "setupapi")]
    extern "system" {
        pub fn SetupDiGetClassDevsW(ClassGuid: *const GUID, Enumerator: *const u16, hwndParent: HWND, Flags: DWORD) -> HDEVINFO;
        pub fn SetupDiDestroyDeviceInfoList(DeviceInfoSet: HDEVINFO) -> BOOL;
        pub fn SetupDiEnumDeviceInfo(DeviceInfoSet: HDEVINFO, MemberIndex: DWORD, DeviceInfoData: *mut SP_DEVINFO_DATA) -> BOOL;
        pub fn SetupDiGetDeviceRegistryPropertyW(
            DeviceInfoSet: HDEVINFO,
            DeviceInfoData: *mut SP_DEVINFO_DATA,
            Property: DWORD,
            PropertyRegDataType: *mut DWORD,
            PropertyBuffer: *mut BYTE,
            PropertyBufferSize: DWORD,
            RequiredSize: *mut DWORD,
        ) -> BOOL;
        pub fn SetupDiOpenDevRegKey(
            DeviceInfoSet: HDEVINFO,
            DeviceInfoData: *mut SP_DEVINFO_DATA,
            Scope: DWORD,
            HwProfile: DWORD,
            KeyType: DWORD,
            samDesired: REGSAM,
        ) -> HKEY;
    }

    #[link(name = "shell32")]
    extern "system" {
        pub fn SHGetFolderPathW(hwnd: HWND, csidl: INT, hToken: HANDLE, dwFlags: DWORD, pszPath: *mut u16) -> HRESULT;
    }

    #[link(name = "ole32")]
    extern "system" {
        pub fn CoInitializeEx(pvReserved: *mut c_void, dwCoInit: DWORD) -> HRESULT;
        pub fn CoUninitialize();
        pub fn CoCreateInstance(
            rclsid: *const GUID,
            pUnkOuter: *mut c_void,
            dwClsContext: DWORD,
            riid: *const GUID,
            ppv: *mut *mut c_void,
        ) -> HRESULT;
    }

    #[link(name = "psapi")]
    extern "system" {
        pub fn GetProcessMemoryInfo(Process: HANDLE, ppsmemCounters: *mut PROCESS_MEMORY_COUNTERS, cb: DWORD) -> BOOL;
    }
}

#[cfg(not(windows))]
pub mod sys {
    use super::*;

    pub unsafe fn GetLastError() -> DWORD { ERROR_NOT_FOUND }
    pub unsafe fn SetLastError(_: DWORD) {}
    pub unsafe fn CloseHandle(_: HANDLE) -> BOOL { TRUE }
    pub unsafe fn GetCurrentProcess() -> HANDLE { std::ptr::null_mut() }
    pub unsafe fn GetCurrentProcessId() -> DWORD { 0 }
    pub unsafe fn GetTickCount() -> DWORD { 0 }
    pub unsafe fn QueryPerformanceFrequency(_: *mut i64) -> BOOL { FALSE }
    pub unsafe fn QueryPerformanceCounter(_: *mut i64) -> BOOL { FALSE }
    pub unsafe fn Sleep(_: DWORD) {}
    pub unsafe fn OutputDebugStringA(_: *const u8) {}
    pub unsafe fn GetModuleHandleW(_: *const u16) -> HMODULE { std::ptr::null_mut() }
    pub unsafe fn GetModuleHandleA(_: *const u8) -> HMODULE { std::ptr::null_mut() }
    pub unsafe fn GetModuleHandleExW(_: DWORD, _: *const u16, _: *mut HMODULE) -> BOOL { FALSE }
    pub unsafe fn GetModuleFileNameW(_: HMODULE, _: *mut u16, _: DWORD) -> DWORD { 0 }
    pub unsafe fn GetModuleFileNameA(_: HMODULE, _: *mut u8, _: DWORD) -> DWORD { 0 }
    pub unsafe fn LoadLibraryExW(_: *const u16, _: HANDLE, _: DWORD) -> HMODULE { std::ptr::null_mut() }
    pub unsafe fn LoadLibraryW(_: *const u16) -> HMODULE { std::ptr::null_mut() }
    pub unsafe fn LoadLibraryA(_: *const u8) -> HMODULE { std::ptr::null_mut() }
    pub unsafe fn FreeLibrary(_: HMODULE) -> BOOL { FALSE }
    pub unsafe fn GetProcAddress(_: HMODULE, _: *const u8) -> FARPROC { std::ptr::null() }
    pub unsafe fn GetFileAttributesW(_: *const u16) -> DWORD { INVALID_FILE_ATTRIBUTES }
    pub unsafe fn SetEnvironmentVariableW(_: *const u16, _: *const u16) -> BOOL { FALSE }
    pub unsafe fn GetEnvironmentVariableW(_: *const u16, _: *mut u16, _: DWORD) -> DWORD { 0 }
    pub unsafe fn CreateFileW(_: *const u16, _: DWORD, _: DWORD, _: *const SECURITY_ATTRIBUTES, _: DWORD, _: DWORD, _: HANDLE) -> HANDLE { INVALID_HANDLE_VALUE }
    pub unsafe fn ReadFile(_: HANDLE, _: *mut c_void, _: DWORD, _: *mut DWORD, _: *mut c_void) -> BOOL { FALSE }
    pub unsafe fn WriteFile(_: HANDLE, _: *const c_void, _: DWORD, _: *mut DWORD, _: *mut c_void) -> BOOL { FALSE }
    pub unsafe fn FlushFileBuffers(_: HANDLE) -> BOOL { FALSE }
    pub unsafe fn SetFilePointer(_: HANDLE, _: LONG, _: *mut LONG, _: DWORD) -> DWORD { 0 }
    pub unsafe fn GetFileType(_: HANDLE) -> DWORD { 0 }
    pub unsafe fn GetFileInformationByHandle(_: HANDLE, _: *mut BY_HANDLE_FILE_INFORMATION) -> BOOL { FALSE }
    pub unsafe fn GetFileSizeEx(_: HANDLE, _: *mut i64) -> BOOL { FALSE }
    pub unsafe fn GetFinalPathNameByHandleW(_: HANDLE, _: *mut u16, _: DWORD, _: DWORD) -> DWORD { 0 }
    pub unsafe fn GetWindowsDirectoryW(_: *mut u16, _: UINT) -> UINT { 0 }
    pub unsafe fn DeleteFileW(_: *const u16) -> BOOL { FALSE }
    pub unsafe fn CopyFileW(_: *const u16, _: *const u16, _: BOOL) -> BOOL { FALSE }
    pub unsafe fn MoveFileExW(_: *const u16, _: *const u16, _: DWORD) -> BOOL { FALSE }
    pub unsafe fn GetStdHandle(_: DWORD) -> HANDLE { INVALID_HANDLE_VALUE }
    pub unsafe fn DuplicateHandle(_: HANDLE, _: HANDLE, _: HANDLE, _: *mut HANDLE, _: DWORD, _: BOOL, _: DWORD) -> BOOL { FALSE }
    pub unsafe fn SetHandleInformation(_: HANDLE, _: DWORD, _: DWORD) -> BOOL { FALSE }
    pub unsafe fn CreateProcessW(_: *const u16, _: *mut u16, _: *const SECURITY_ATTRIBUTES, _: *const SECURITY_ATTRIBUTES, _: BOOL, _: DWORD, _: *mut c_void, _: *const u16, _: *const STARTUPINFOW, _: *mut PROCESS_INFORMATION) -> BOOL { FALSE }
    pub unsafe fn CreateProcessA(_: *const u8, _: *mut u8, _: *const SECURITY_ATTRIBUTES, _: *const SECURITY_ATTRIBUTES, _: BOOL, _: DWORD, _: *mut c_void, _: *const u8, _: *const STARTUPINFOA, _: *mut PROCESS_INFORMATION) -> BOOL { FALSE }
    pub unsafe fn WaitForSingleObject(_: HANDLE, _: DWORD) -> DWORD { WAIT_FAILED }
    pub unsafe fn GetExitCodeProcess(_: HANDLE, _: *mut DWORD) -> BOOL { FALSE }
    pub unsafe fn TerminateProcess(_: HANDLE, _: UINT) -> BOOL { FALSE }
    pub unsafe fn CreateMutexW(_: *const SECURITY_ATTRIBUTES, _: BOOL, _: *const u16) -> HANDLE { std::ptr::null_mut() }
    pub unsafe fn ReleaseMutex(_: HANDLE) -> BOOL { FALSE }
    pub unsafe fn LocalFree(_: *mut c_void) -> *mut c_void { std::ptr::null_mut() }
    pub unsafe fn InitializeProcThreadAttributeList(_: LPPROC_THREAD_ATTRIBUTE_LIST, _: DWORD, _: DWORD, _: *mut usize) -> BOOL { FALSE }
    pub unsafe fn UpdateProcThreadAttribute(_: LPPROC_THREAD_ATTRIBUTE_LIST, _: DWORD, _: usize, _: *mut c_void, _: usize, _: *mut c_void, _: *mut usize) -> BOOL { FALSE }
    pub unsafe fn DeleteProcThreadAttributeList(_: LPPROC_THREAD_ATTRIBUTE_LIST) {}
    pub unsafe fn CreateToolhelp32Snapshot(_: DWORD, _: DWORD) -> HANDLE { INVALID_HANDLE_VALUE }
    pub unsafe fn Process32FirstW(_: HANDLE, _: *mut PROCESSENTRY32W) -> BOOL { FALSE }
    pub unsafe fn Process32NextW(_: HANDLE, _: *mut PROCESSENTRY32W) -> BOOL { FALSE }
    pub unsafe fn Module32FirstW(_: HANDLE, _: *mut MODULEENTRY32W) -> BOOL { FALSE }
    pub unsafe fn Module32NextW(_: HANDLE, _: *mut MODULEENTRY32W) -> BOOL { FALSE }
    pub unsafe fn Thread32First(_: HANDLE, _: *mut THREADENTRY32) -> BOOL { FALSE }
    pub unsafe fn Thread32Next(_: HANDLE, _: *mut THREADENTRY32) -> BOOL { FALSE }
    pub unsafe fn OpenProcess(_: DWORD, _: BOOL, _: DWORD) -> HANDLE { std::ptr::null_mut() }
    pub unsafe fn OpenThread(_: DWORD, _: BOOL, _: DWORD) -> HANDLE { std::ptr::null_mut() }
    pub unsafe fn SuspendThread(_: HANDLE) -> DWORD { u32::MAX }
    pub unsafe fn ResumeThread(_: HANDLE) -> DWORD { u32::MAX }
    pub unsafe fn GetThreadContext(_: HANDLE, _: *mut c_void) -> BOOL { FALSE }
    pub unsafe fn ReadProcessMemory(_: HANDLE, _: *const c_void, _: *mut c_void, _: usize, _: *mut usize) -> BOOL { FALSE }
    pub unsafe fn GetProcessWindowStation() -> HWINSTA { std::ptr::null_mut() }
    pub unsafe fn GetUserObjectInformationW(_: HANDLE, _: INT, _: *mut c_void, _: DWORD, _: *mut DWORD) -> BOOL { FALSE }
    pub unsafe extern "system" fn DefWindowProcW(_: HWND, _: UINT, _: WPARAM, _: LPARAM) -> LRESULT { 0 }
    pub unsafe extern "system" fn DefWindowProcA(_: HWND, _: UINT, _: WPARAM, _: LPARAM) -> LRESULT { 0 }
    pub unsafe fn RegisterClassW(_: *const WNDCLASSW) -> ATOM { 0 }
    pub unsafe fn RegisterClassA(_: *const WNDCLASSA) -> ATOM { 0 }
    pub unsafe fn UnregisterClassW(_: *const u16, _: HINSTANCE) -> BOOL { FALSE }
    pub unsafe fn CreateWindowExW(_: DWORD, _: *const u16, _: *const u16, _: DWORD, _: INT, _: INT, _: INT, _: INT, _: HWND, _: HANDLE, _: HINSTANCE, _: *mut c_void) -> HWND { std::ptr::null_mut() }
    pub unsafe fn CreateWindowExA(_: DWORD, _: *const u8, _: *const u8, _: DWORD, _: INT, _: INT, _: INT, _: INT, _: HWND, _: HANDLE, _: HINSTANCE, _: *mut c_void) -> HWND { std::ptr::null_mut() }
    pub unsafe fn DestroyWindow(_: HWND) -> BOOL { FALSE }
    pub unsafe fn IsWindow(_: HWND) -> BOOL { FALSE }
    pub unsafe fn IsWindowVisible(_: HWND) -> BOOL { FALSE }
    pub unsafe fn IsIconic(_: HWND) -> BOOL { FALSE }
    pub unsafe fn AdjustWindowRect(_: *mut RECT, _: DWORD, _: BOOL) -> BOOL { FALSE }
    pub unsafe fn GetClientRect(_: HWND, _: *mut RECT) -> BOOL { FALSE }
    pub unsafe fn ClientToScreen(_: HWND, _: *mut POINT) -> BOOL { FALSE }
    pub unsafe fn WindowFromPoint(_: POINT) -> HWND { std::ptr::null_mut() }
    pub unsafe fn GetClassNameW(_: HWND, _: *mut u16, _: INT) -> INT { 0 }
    pub unsafe fn GetWindowLongW(_: HWND, _: INT) -> LONG { 0 }
    pub unsafe fn GetSystemMetrics(_: INT) -> INT { 0 }
    pub unsafe fn SetWindowPos(_: HWND, _: HWND, _: INT, _: INT, _: INT, _: INT, _: UINT) -> BOOL { FALSE }
    pub unsafe fn ShowWindow(_: HWND, _: INT) -> BOOL { FALSE }
    pub unsafe fn ShowWindowAsync(_: HWND, _: INT) -> BOOL { FALSE }
    pub unsafe fn SetForegroundWindow(_: HWND) -> BOOL { FALSE }
    pub unsafe fn UpdateWindow(_: HWND) -> BOOL { FALSE }
    pub unsafe fn GetDC(_: HWND) -> HDC { std::ptr::null_mut() }
    pub unsafe fn ReleaseDC(_: HWND, _: HDC) -> INT { 0 }
    pub unsafe fn PeekMessageW(_: *mut MSG, _: HWND, _: UINT, _: UINT, _: UINT) -> BOOL { FALSE }
    pub unsafe fn PeekMessageA(_: *mut MSG, _: HWND, _: UINT, _: UINT, _: UINT) -> BOOL { FALSE }
    pub unsafe fn TranslateMessage(_: *const MSG) -> BOOL { FALSE }
    pub unsafe fn DispatchMessageW(_: *const MSG) -> LRESULT { 0 }
    pub unsafe fn DispatchMessageA(_: *const MSG) -> LRESULT { 0 }
    pub unsafe fn PostMessageW(_: HWND, _: UINT, _: WPARAM, _: LPARAM) -> BOOL { FALSE }
    pub unsafe fn EnumWindows(_: WNDENUMPROC, _: LPARAM) -> BOOL { FALSE }
    pub unsafe fn GetWindowThreadProcessId(_: HWND, _: *mut DWORD) -> DWORD { 0 }
    pub unsafe fn GetWindow(_: HWND, _: UINT) -> HWND { std::ptr::null_mut() }
    pub unsafe fn GetWindowTextW(_: HWND, _: *mut u16, _: INT) -> INT { 0 }
    pub unsafe fn WaitForInputIdle(_: HANDLE, _: DWORD) -> DWORD { WAIT_FAILED }
    pub unsafe fn GdiFlush() -> BOOL { FALSE }
    pub unsafe fn GetPixel(_: HDC, _: INT, _: INT) -> COLORREF { CLR_INVALID }
    pub unsafe fn ChoosePixelFormat(_: HDC, _: *const PIXELFORMATDESCRIPTOR) -> INT { 0 }
    pub unsafe fn SetPixelFormat(_: HDC, _: INT, _: *const PIXELFORMATDESCRIPTOR) -> BOOL { FALSE }
    pub unsafe fn SwapBuffers(_: HDC) -> BOOL { FALSE }
    pub unsafe fn RegOpenKeyExW(_: HKEY, _: *const u16, _: DWORD, _: REGSAM, _: *mut HKEY) -> LSTATUS { ERROR_NOT_FOUND as LSTATUS }
    pub unsafe fn RegCreateKeyExW(_: HKEY, _: *const u16, _: DWORD, _: *mut u16, _: DWORD, _: REGSAM, _: *const SECURITY_ATTRIBUTES, _: *mut HKEY, _: *mut DWORD) -> LSTATUS { ERROR_NOT_FOUND as LSTATUS }
    pub unsafe fn RegCloseKey(_: HKEY) -> LSTATUS { ERROR_SUCCESS as LSTATUS }
    pub unsafe fn RegQueryValueExW(_: HKEY, _: *const u16, _: *mut DWORD, _: *mut DWORD, _: *mut BYTE, _: *mut DWORD) -> LSTATUS { ERROR_NOT_FOUND as LSTATUS }
    pub unsafe fn RegSetValueExW(_: HKEY, _: *const u16, _: DWORD, _: DWORD, _: *const BYTE, _: DWORD) -> LSTATUS { ERROR_ACCESS_DENIED as LSTATUS }
    pub unsafe fn RegDeleteValueW(_: HKEY, _: *const u16) -> LSTATUS { ERROR_ACCESS_DENIED as LSTATUS }
    pub unsafe fn RegFlushKey(_: HKEY) -> LSTATUS { ERROR_SUCCESS as LSTATUS }
    pub unsafe fn GetSecurityInfo(_: HANDLE, _: DWORD, _: DWORD, _: *mut PSID, _: *mut PSID, _: *mut PACL, _: *mut PACL, _: *mut PSECURITY_DESCRIPTOR) -> DWORD { ERROR_ACCESS_DENIED }
    pub unsafe fn CreateWellKnownSid(_: DWORD, _: PSID, _: PSID, _: *mut DWORD) -> BOOL { FALSE }
    pub unsafe fn AllocateAndInitializeSid(_: *const SID_IDENTIFIER_AUTHORITY, _: BYTE, _: DWORD, _: DWORD, _: DWORD, _: DWORD, _: DWORD, _: DWORD, _: DWORD, _: DWORD, _: *mut PSID) -> BOOL { FALSE }
    pub unsafe fn FreeSid(_: PSID) -> *mut c_void { std::ptr::null_mut() }
    pub unsafe fn EqualSid(_: PSID, _: PSID) -> BOOL { FALSE }
    pub unsafe fn GetAclInformation(_: PACL, _: *mut c_void, _: DWORD, _: DWORD) -> BOOL { FALSE }
    pub unsafe fn GetAce(_: PACL, _: DWORD, _: *mut *mut c_void) -> BOOL { FALSE }
    pub unsafe fn SetupDiGetClassDevsW(_: *const GUID, _: *const u16, _: HWND, _: DWORD) -> HDEVINFO { INVALID_HANDLE_VALUE }
    pub unsafe fn SetupDiDestroyDeviceInfoList(_: HDEVINFO) -> BOOL { TRUE }
    pub unsafe fn SetupDiEnumDeviceInfo(_: HDEVINFO, _: DWORD, _: *mut SP_DEVINFO_DATA) -> BOOL { FALSE }
    pub unsafe fn SetupDiGetDeviceRegistryPropertyW(_: HDEVINFO, _: *mut SP_DEVINFO_DATA, _: DWORD, _: *mut DWORD, _: *mut BYTE, _: DWORD, _: *mut DWORD) -> BOOL { FALSE }
    pub unsafe fn SetupDiOpenDevRegKey(_: HDEVINFO, _: *mut SP_DEVINFO_DATA, _: DWORD, _: DWORD, _: DWORD, _: REGSAM) -> HKEY { INVALID_HANDLE_VALUE }
    pub unsafe fn SHGetFolderPathW(_: HWND, _: INT, _: HANDLE, _: DWORD, _: *mut u16) -> HRESULT { -1 }
    pub unsafe fn CoInitializeEx(_: *mut c_void, _: DWORD) -> HRESULT { -1 }
    pub unsafe fn CoUninitialize() {}
    pub unsafe fn CoCreateInstance(_: *const GUID, _: *mut c_void, _: DWORD, _: *const GUID, _: *mut *mut c_void) -> HRESULT { -1 }
    pub unsafe fn GetProcessMemoryInfo(_: HANDLE, _: *mut PROCESS_MEMORY_COUNTERS, _: DWORD) -> BOOL { FALSE }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn abi_struct_sizes_and_offsets_match_mingw() {
        assert_eq!(size_of::<PIXELFORMATDESCRIPTOR>(), 40);
        assert_eq!(size_of::<RECT>(), 16);
        assert_eq!(size_of::<POINT>(), 8);
        assert_eq!(size_of::<BY_HANDLE_FILE_INFORMATION>(), 52);
        assert_eq!(size_of::<USEROBJECTFLAGS>(), 12);
        assert_eq!(size_of::<THREADENTRY32>(), 28);
        assert_eq!(size_of::<ACL_SIZE_INFORMATION>(), 12);
        assert_eq!(size_of::<ACCESS_ALLOWED_ACE>(), 12);
        assert_eq!(offset_of!(ACCESS_ALLOWED_ACE, SidStart), 8);
        assert_eq!(size_of::<SID_IDENTIFIER_AUTHORITY>(), 6);
        assert_eq!(size_of::<QemuLightningOpenGLStatus>(), 32);
        assert_eq!(size_of::<AMD64_CONTEXT>(), 1232);
        assert_eq!(size_of::<X86_CONTEXT>(), 716);
        assert_eq!(size_of::<VkPhysicalDeviceProperties>(), 824);

        if size_of::<usize>() == 8 {
            assert_eq!(size_of::<WNDCLASSW>(), 72);
            assert_eq!(size_of::<WNDCLASSA>(), 72);
            assert_eq!(size_of::<MSG>(), 48);
            assert_eq!(size_of::<STARTUPINFOW>(), 104);
            assert_eq!(size_of::<STARTUPINFOA>(), 104);
            assert_eq!(size_of::<STARTUPINFOEXW>(), 112);
            assert_eq!(offset_of!(STARTUPINFOEXW, lpAttributeList), 104);
            assert_eq!(size_of::<PROCESS_INFORMATION>(), 24);
            assert_eq!(size_of::<SECURITY_ATTRIBUTES>(), 24);
            assert_eq!(size_of::<PROCESSENTRY32W>(), 568);
            assert_eq!(offset_of!(PROCESSENTRY32W, th32ProcessID), 8);
            assert_eq!(offset_of!(PROCESSENTRY32W, szExeFile), 44);
            assert_eq!(size_of::<MODULEENTRY32W>(), 1080);
            assert_eq!(offset_of!(MODULEENTRY32W, modBaseAddr), 24);
            assert_eq!(offset_of!(MODULEENTRY32W, modBaseSize), 32);
            assert_eq!(offset_of!(MODULEENTRY32W, szModule), 48);
            assert_eq!(offset_of!(MODULEENTRY32W, szExePath), 560);
            assert_eq!(size_of::<SP_DEVINFO_DATA>(), 32);
            assert_eq!(size_of::<PROCESS_MEMORY_COUNTERS>(), 72);
            assert_eq!(offset_of!(PROCESS_MEMORY_COUNTERS, PagefileUsage), 56);
            assert_eq!(offset_of!(IShellLinkWVtbl, SetDescription), 56);
            assert_eq!(offset_of!(IShellLinkWVtbl, SetWorkingDirectory), 72);
            assert_eq!(offset_of!(IShellLinkWVtbl, SetArguments), 88);
            assert_eq!(offset_of!(IShellLinkWVtbl, SetIconLocation), 136);
            assert_eq!(offset_of!(IShellLinkWVtbl, SetPath), 160);
            assert_eq!(offset_of!(IPersistFileVtbl, Save), 48);
        } else {
            assert_eq!(size_of::<WNDCLASSW>(), 40);
            assert_eq!(size_of::<MSG>(), 28);
            assert_eq!(size_of::<STARTUPINFOW>(), 68);
            assert_eq!(size_of::<STARTUPINFOEXW>(), 72);
            assert_eq!(size_of::<PROCESS_INFORMATION>(), 16);
            assert_eq!(size_of::<SECURITY_ATTRIBUTES>(), 12);
            assert_eq!(size_of::<PROCESSENTRY32W>(), 556);
            assert_eq!(size_of::<MODULEENTRY32W>(), 1064);
            assert_eq!(size_of::<SP_DEVINFO_DATA>(), 28);
            assert_eq!(size_of::<PROCESS_MEMORY_COUNTERS>(), 40);
            assert_eq!(offset_of!(IShellLinkWVtbl, SetPath), 80);
            assert_eq!(offset_of!(IPersistFileVtbl, Save), 24);
        }
    }
}
