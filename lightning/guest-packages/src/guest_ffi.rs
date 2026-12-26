//! Module: lightning.guest_packages.guest_ffi
//! Purpose: Minimal ABI-exact Win32, NT, SetupAPI, CfgMgr32, Shell32, and Advapi32 FFI
//! for the pure-Rust guest package setup backend (`i686` NT5/ReactOS and `x86_64` Windows).
//! Created: 2026-12-25
//! Architecture: Standard `#[repr(C)]` structs match both 32-bit and 64-bit Windows ABIs;
//! `cfg(not(windows))` stubs let all guest setup, recovery, and bundle code typecheck
//! cleanly under `cargo test` on Linux hosts.
#![allow(non_camel_case_types, non_snake_case, dead_code, clippy::too_many_arguments)]

use core::ffi::{c_char, c_void};
use core::ptr;

pub type BOOL = i32;
pub type BYTE = u8;
pub type WORD = u16;
pub type DWORD = u32;
pub type UINT = u32;
pub type ULONG = u32;
pub type LONG = i32;
pub type WCHAR = u16;
pub type HANDLE = *mut c_void;
pub type HKEY = *mut c_void;
pub type HMODULE = *mut c_void;
pub type HWND = *mut c_void;
pub type HDEVINFO = *mut c_void;
pub type HINF = *mut c_void;
pub type FARPROC = *const c_void;

pub const INVALID_HANDLE_VALUE: HANDLE = (-1isize) as HANDLE;
pub const INVALID_FILE_ATTRIBUTES: DWORD = 0xFFFF_FFFF;
pub const FILE_ATTRIBUTE_READONLY: DWORD = 0x0000_0001;
pub const FILE_ATTRIBUTE_DIRECTORY: DWORD = 0x0000_0010;
pub const FILE_ATTRIBUTE_REPARSE_POINT: DWORD = 0x0000_0400;

pub const ERROR_SUCCESS: i32 = 0;
pub const ERROR_FILE_NOT_FOUND: i32 = 2;
pub const ERROR_PATH_NOT_FOUND: i32 = 3;
pub const ERROR_ACCESS_DENIED: i32 = 5;
pub const ERROR_INVALID_DATA: i32 = 13;
pub const ERROR_FILE_EXISTS: i32 = 80;
pub const ERROR_INVALID_PARAMETER: i32 = 87;
pub const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
pub const ERROR_BUSY: i32 = 170;
pub const ERROR_ALREADY_EXISTS: i32 = 183;
pub const ERROR_NO_MORE_ITEMS: i32 = 259;

pub const HKEY_LOCAL_MACHINE: HKEY = 0x8000_0002usize as HKEY;
pub const KEY_QUERY_VALUE: DWORD = 0x0001;
pub const KEY_SET_VALUE: DWORD = 0x0002;
pub const KEY_READ: DWORD = 0x0002_0019;
pub const KEY_ALL_ACCESS: DWORD = 0x000F_003F;
pub const REG_SZ: DWORD = 1;
pub const REG_EXPAND_SZ: DWORD = 2;
pub const REG_DWORD: DWORD = 4;

pub const SERVICE_KERNEL_DRIVER: DWORD = 1;
pub const SERVICE_BOOT_START: DWORD = 0;
pub const SERVICE_SYSTEM_START: DWORD = 1;
pub const SERVICE_DISABLED: DWORD = 4;

pub const PROCESSOR_ARCHITECTURE_INTEL: WORD = 0;
pub const PROCESSOR_ARCHITECTURE_AMD64: WORD = 9;

pub const TOKEN_QUERY: DWORD = 0x0008;
pub const TOKEN_ADJUST_PRIVILEGES: DWORD = 0x0020;
pub const SE_PRIVILEGE_ENABLED: DWORD = 0x0000_0002;

pub const MOVEFILE_REPLACE_EXISTING: DWORD = 0x1;
pub const MOVEFILE_DELAY_UNTIL_REBOOT: DWORD = 0x4;

pub const INF_STYLE_WIN4: DWORD = 0x2;
pub const DIGCF_PRESENT: DWORD = 0x2;
pub const DIGCF_ALLCLASSES: DWORD = 0x4;
pub const DICS_ENABLE: DWORD = 1;
pub const DICS_DISABLE: DWORD = 2;
pub const DICS_FLAG_GLOBAL: DWORD = 1;
pub const DIF_PROPERTYCHANGE: DWORD = 0x12;
pub const DIREG_DRV: DWORD = 2;
pub const SPDRP_HARDWAREID: DWORD = 0x1;
pub const SPDRP_SERVICE: DWORD = 0x4;
pub const SPDRP_CLASSGUID: DWORD = 0x8;
pub const SPDRP_DRIVER: DWORD = 0x9;
pub const SPDRP_CONFIGFLAGS: DWORD = 0xA;
pub const SPDRP_FRIENDLYNAME: DWORD = 0xC;
pub const CONFIGFLAG_DISABLED: DWORD = 0x1;
pub const SPOST_NONE: DWORD = 0;
pub const SP_COPY_NOOVERWRITE: DWORD = 0x0000_0008;

pub const CR_SUCCESS: ULONG = 0;
pub const DN_STARTED: ULONG = 0x0000_0008;
pub const CM_PROB_NOT_CONFIGURED: ULONG = 1;
pub const CM_REENUMERATE_SYNCHRONOUS: ULONG = 1;

pub const MB_YESNO: UINT = 0x0000_0004;
pub const MB_ICONERROR: UINT = 0x0000_0010;
pub const MB_ICONQUESTION: UINT = 0x0000_0020;
pub const MB_ICONINFORMATION: UINT = 0x0000_0040;
pub const IDYES: i32 = 6;
pub const BIF_RETURNONLYFSDIRS: UINT = 0x0001;

pub const EWX_REBOOT: UINT = 0x0000_0002;
pub const SHTDN_REASON_MAJOR_APPLICATION: DWORD = 0x0004_0000;
pub const SHTDN_REASON_FLAG_PLANNED: DWORD = 0x8000_0000;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct LUID {
    pub LowPart: DWORD,
    pub HighPart: LONG,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct LUID_AND_ATTRIBUTES {
    pub Luid: LUID,
    pub Attributes: DWORD,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TOKEN_PRIVILEGES {
    pub PrivilegeCount: DWORD,
    pub Privileges: [LUID_AND_ATTRIBUTES; 1],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FILETIME {
    pub dwLowDateTime: DWORD,
    pub dwHighDateTime: DWORD,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SYSTEM_INFO {
    pub wProcessorArchitecture: WORD,
    pub wReserved: WORD,
    pub dwPageSize: DWORD,
    pub lpMinimumApplicationAddress: usize,
    pub lpMaximumApplicationAddress: usize,
    pub dwActiveProcessorMask: usize,
    pub dwNumberOfProcessors: DWORD,
    pub dwProcessorType: DWORD,
    pub dwAllocationGranularity: DWORD,
    pub wProcessorLevel: WORD,
    pub wProcessorRevision: WORD,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct UNICODE_STRING {
    pub Length: WORD,
    pub MaximumLength: WORD,
    pub Buffer: *mut WCHAR,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OBJECT_ATTRIBUTES {
    pub Length: ULONG,
    pub RootDirectory: HANDLE,
    pub ObjectName: *mut UNICODE_STRING,
    pub Attributes: ULONG,
    pub SecurityDescriptor: *mut c_void,
    pub SecurityQualityOfService: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SP_DEVINFO_DATA {
    pub cbSize: DWORD,
    pub ClassGuid: [u8; 16],
    pub DevInst: DWORD,
    pub Reserved: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SP_CLASSINSTALL_HEADER {
    pub cbSize: DWORD,
    pub InstallFunction: DWORD,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SP_PROPCHANGE_PARAMS {
    pub ClassInstallHeader: SP_CLASSINSTALL_HEADER,
    pub StateChange: DWORD,
    pub Scope: DWORD,
    pub HwProfile: DWORD,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct INFCONTEXT {
    pub Inf: *mut c_void,
    pub CurrentInf: *mut c_void,
    pub Section: UINT,
    pub Line: UINT,
}

impl Default for INFCONTEXT {
    fn default() -> Self {
        Self {
            Inf: ptr::null_mut(),
            CurrentInf: ptr::null_mut(),
            Section: 0,
            Line: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SYSTEM_TIMEOFDAY_INFORMATION {
    pub BootTime: i64,
    pub CurrentTime: i64,
    pub TimeZoneBias: i64,
    pub TimeZoneId: ULONG,
    pub Reserved: ULONG,
    pub BootTimeBias: u64,
    pub SleepTimeBias: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RTL_PROCESS_MODULE_INFORMATION {
    pub Section: *mut c_void,
    pub MappedBase: *mut c_void,
    pub ImageBase: *mut c_void,
    pub ImageSize: ULONG,
    pub Flags: ULONG,
    pub LoadOrderIndex: WORD,
    pub InitOrderIndex: WORD,
    pub LoadCount: WORD,
    pub OffsetToFileName: WORD,
    pub FullPathName: [u8; 256],
}

#[repr(C)]
pub struct BROWSEINFOW {
    pub hwndOwner: HWND,
    pub pidlRoot: *const c_void,
    pub pszDisplayName: *mut WCHAR,
    pub lpszTitle: *const WCHAR,
    pub ulFlags: UINT,
    pub lpfn: *const c_void,
    pub lParam: isize,
    pub iImage: i32,
}

impl Default for BROWSEINFOW {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}

pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub fn from_wide_nul(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

#[cfg(windows)]
pub mod sys {
    use super::*;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn GetCurrentProcess() -> HANDLE;
        pub fn GetModuleHandleW(name: *const WCHAR) -> HMODULE;
        pub fn GetModuleFileNameW(module: HMODULE, buf: *mut WCHAR, size: DWORD) -> DWORD;
        pub fn LoadLibraryW(name: *const WCHAR) -> HMODULE;
        pub fn FreeLibrary(module: HMODULE) -> BOOL;
        pub fn GetProcAddress(module: HMODULE, name: *const c_char) -> FARPROC;
        pub fn GetLastError() -> DWORD;
        pub fn SetLastError(err: DWORD);
        pub fn CloseHandle(handle: HANDLE) -> BOOL;
        pub fn GetTickCount() -> DWORD;
        pub fn Sleep(ms: DWORD);
        pub fn GetSystemInfo(info: *mut SYSTEM_INFO);
        pub fn GetWindowsDirectoryW(buf: *mut WCHAR, size: UINT) -> UINT;
        pub fn GetFileAttributesW(path: *const WCHAR) -> DWORD;
        pub fn SetFileAttributesW(path: *const WCHAR, attrs: DWORD) -> BOOL;
        pub fn CreateDirectoryW(path: *const WCHAR, sa: *mut c_void) -> BOOL;
        pub fn CopyFileW(src: *const WCHAR, dst: *const WCHAR, fail_if_exists: BOOL) -> BOOL;
        pub fn MoveFileExW(src: *const WCHAR, dst: *const WCHAR, flags: DWORD) -> BOOL;
        pub fn OutputDebugStringW(msg: *const WCHAR);
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        pub fn OpenProcessToken(proc: HANDLE, access: DWORD, out: *mut HANDLE) -> BOOL;
        pub fn LookupPrivilegeValueW(sys: *const WCHAR, name: *const WCHAR, luid: *mut LUID) -> BOOL;
        pub fn AdjustTokenPrivileges(
            token: HANDLE,
            disable_all: BOOL,
            new_state: *const TOKEN_PRIVILEGES,
            buf_len: DWORD,
            prev: *mut TOKEN_PRIVILEGES,
            ret_len: *mut DWORD,
        ) -> BOOL;
        pub fn RegOpenKeyExW(
            hkey: HKEY,
            subkey: *const WCHAR,
            options: DWORD,
            sam: DWORD,
            out: *mut HKEY,
        ) -> i32;
        pub fn RegCreateKeyExW(
            hkey: HKEY,
            subkey: *const WCHAR,
            reserved: DWORD,
            class: *mut WCHAR,
            options: DWORD,
            sam: DWORD,
            sa: *mut c_void,
            out: *mut HKEY,
            disp: *mut DWORD,
        ) -> i32;
        pub fn RegCloseKey(hkey: HKEY) -> i32;
        pub fn RegFlushKey(hkey: HKEY) -> i32;
        pub fn RegDeleteKeyW(hkey: HKEY, subkey: *const WCHAR) -> i32;
        pub fn RegDeleteValueW(hkey: HKEY, name: *const WCHAR) -> i32;
        pub fn RegEnumKeyExW(
            hkey: HKEY,
            index: DWORD,
            name: *mut WCHAR,
            name_len: *mut DWORD,
            reserved: *mut DWORD,
            class: *mut WCHAR,
            class_len: *mut DWORD,
            last_write: *mut FILETIME,
        ) -> i32;
        pub fn RegEnumValueW(
            hkey: HKEY,
            index: DWORD,
            name: *mut WCHAR,
            name_len: *mut DWORD,
            reserved: *mut DWORD,
            val_type: *mut DWORD,
            data: *mut BYTE,
            data_len: *mut DWORD,
        ) -> i32;
        pub fn RegQueryValueExW(
            hkey: HKEY,
            name: *const WCHAR,
            reserved: *mut DWORD,
            val_type: *mut DWORD,
            data: *mut BYTE,
            data_len: *mut DWORD,
        ) -> i32;
        pub fn RegSetValueExW(
            hkey: HKEY,
            name: *const WCHAR,
            reserved: DWORD,
            val_type: DWORD,
            data: *const BYTE,
            data_len: DWORD,
        ) -> i32;
        pub fn RegQueryInfoKeyW(
            hkey: HKEY,
            class: *mut WCHAR,
            class_len: *mut DWORD,
            reserved: *mut DWORD,
            subkeys: *mut DWORD,
            max_subkey: *mut DWORD,
            max_class: *mut DWORD,
            values: *mut DWORD,
            max_val_name: *mut DWORD,
            max_val: *mut DWORD,
            sd: *mut DWORD,
            last_write: *mut FILETIME,
        ) -> i32;
        pub fn RegSaveKeyW(hkey: HKEY, file: *const WCHAR, sa: *mut c_void) -> i32;
        pub fn RegLoadKeyW(hkey: HKEY, subkey: *const WCHAR, file: *const WCHAR) -> i32;
        pub fn RegUnLoadKeyW(hkey: HKEY, subkey: *const WCHAR) -> i32;
    }

    #[link(name = "setupapi")]
    unsafe extern "system" {
        pub fn SetupOpenInfFileW(
            file: *const WCHAR,
            class: *const WCHAR,
            style: DWORD,
            err_line: *mut UINT,
        ) -> HINF;
        pub fn SetupCloseInfFile(inf: HINF);
        pub fn SetupEnumInfSectionsW(
            inf: HINF,
            index: UINT,
            buf: *mut WCHAR,
            buf_size: UINT,
            req: *mut UINT,
        ) -> BOOL;
        pub fn SetupFindFirstLineW(
            inf: HINF,
            section: *const WCHAR,
            key: *const WCHAR,
            ctx: *mut INFCONTEXT,
        ) -> BOOL;
        pub fn SetupFindNextMatchLineW(
            ctx_in: *const INFCONTEXT,
            key: *const WCHAR,
            ctx_out: *mut INFCONTEXT,
        ) -> BOOL;
        pub fn SetupGetStringFieldW(
            ctx: *const INFCONTEXT,
            index: DWORD,
            buf: *mut WCHAR,
            buf_size: DWORD,
            req: *mut DWORD,
        ) -> BOOL;
        pub fn SetupGetIntField(ctx: *const INFCONTEXT, index: DWORD, val: *mut i32) -> BOOL;
        pub fn SetupCopyOEMInfW(
            src: *const WCHAR,
            media: *const WCHAR,
            media_type: DWORD,
            copy_style: DWORD,
            dst: *mut WCHAR,
            dst_size: DWORD,
            req: *mut DWORD,
            dst_component: *mut *mut WCHAR,
        ) -> BOOL;
        pub fn SetupDiGetClassDevsW(
            class_guid: *const c_void,
            enumerator: *const WCHAR,
            hwnd: HWND,
            flags: DWORD,
        ) -> HDEVINFO;
        pub fn SetupDiCreateDeviceInfoList(class_guid: *const c_void, hwnd: HWND) -> HDEVINFO;
        pub fn SetupDiDestroyDeviceInfoList(set: HDEVINFO) -> BOOL;
        pub fn SetupDiEnumDeviceInfo(set: HDEVINFO, index: DWORD, data: *mut SP_DEVINFO_DATA) -> BOOL;
        pub fn SetupDiOpenDeviceInfoW(
            set: HDEVINFO,
            instance_id: *const WCHAR,
            hwnd: HWND,
            flags: DWORD,
            data: *mut SP_DEVINFO_DATA,
        ) -> BOOL;
        pub fn SetupDiGetDeviceRegistryPropertyW(
            set: HDEVINFO,
            data: *mut SP_DEVINFO_DATA,
            prop: DWORD,
            reg_type: *mut DWORD,
            buf: *mut BYTE,
            buf_size: DWORD,
            req: *mut DWORD,
        ) -> BOOL;
        pub fn SetupDiGetDeviceInstanceIdW(
            set: HDEVINFO,
            data: *mut SP_DEVINFO_DATA,
            buf: *mut WCHAR,
            buf_chars: DWORD,
            req: *mut DWORD,
        ) -> BOOL;
        pub fn SetupDiOpenDevRegKey(
            set: HDEVINFO,
            data: *mut SP_DEVINFO_DATA,
            scope: DWORD,
            profile: DWORD,
            key_type: DWORD,
            sam: DWORD,
        ) -> HKEY;
        pub fn SetupDiSetClassInstallParamsW(
            set: HDEVINFO,
            data: *mut SP_DEVINFO_DATA,
            header: *const SP_CLASSINSTALL_HEADER,
            size: DWORD,
        ) -> BOOL;
        pub fn SetupDiCallClassInstaller(
            func: DWORD,
            set: HDEVINFO,
            data: *mut SP_DEVINFO_DATA,
        ) -> BOOL;
    }

    #[link(name = "cfgmgr32")]
    unsafe extern "system" {
        pub fn CM_Get_DevNode_Status(
            status: *mut ULONG,
            problem: *mut ULONG,
            devinst: DWORD,
            flags: ULONG,
        ) -> ULONG;
        pub fn CM_Set_DevNode_Problem(devinst: DWORD, problem: ULONG, flags: ULONG) -> ULONG;
        pub fn CM_Reenumerate_DevNode(devinst: DWORD, flags: ULONG) -> ULONG;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        pub fn MessageBoxW(hwnd: HWND, text: *const WCHAR, title: *const WCHAR, flags: UINT) -> i32;
        pub fn ExitWindowsEx(flags: UINT, reason: DWORD) -> BOOL;
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        pub fn IsUserAnAdmin() -> BOOL;
        pub fn SHBrowseForFolderW(bi: *mut BROWSEINFOW) -> *mut c_void;
        pub fn SHGetPathFromIDListW(pidl: *const c_void, path: *mut WCHAR) -> BOOL;
        pub fn ILFree(pidl: *mut c_void);
    }
}

#[cfg(not(windows))]
pub mod sys {
    use super::*;

    pub unsafe fn GetCurrentProcess() -> HANDLE { ptr::null_mut() }
    pub unsafe fn GetModuleHandleW(_name: *const WCHAR) -> HMODULE { ptr::null_mut() }
    pub unsafe fn GetModuleFileNameW(_m: HMODULE, _b: *mut WCHAR, _s: DWORD) -> DWORD { 0 }
    pub unsafe fn LoadLibraryW(_n: *const WCHAR) -> HMODULE { ptr::null_mut() }
    pub unsafe fn FreeLibrary(_m: HMODULE) -> BOOL { 0 }
    pub unsafe fn GetProcAddress(_m: HMODULE, _n: *const c_char) -> FARPROC { ptr::null() }
    pub unsafe fn GetLastError() -> DWORD { 0 }
    pub unsafe fn SetLastError(_e: DWORD) {}
    pub unsafe fn CloseHandle(_h: HANDLE) -> BOOL { 0 }
    pub unsafe fn GetTickCount() -> DWORD { 0 }
    pub unsafe fn Sleep(_ms: DWORD) {}
    pub unsafe fn GetSystemInfo(_info: *mut SYSTEM_INFO) {}
    pub unsafe fn GetWindowsDirectoryW(_buf: *mut WCHAR, _size: UINT) -> UINT { 0 }
    pub unsafe fn GetFileAttributesW(_path: *const WCHAR) -> DWORD { INVALID_FILE_ATTRIBUTES }
    pub unsafe fn SetFileAttributesW(_path: *const WCHAR, _attrs: DWORD) -> BOOL { 0 }
    pub unsafe fn CreateDirectoryW(_path: *const WCHAR, _sa: *mut c_void) -> BOOL { 0 }
    pub unsafe fn CopyFileW(_s: *const WCHAR, _d: *const WCHAR, _f: BOOL) -> BOOL { 0 }
    pub unsafe fn MoveFileExW(_s: *const WCHAR, _d: *const WCHAR, _f: DWORD) -> BOOL { 0 }
    pub unsafe fn OutputDebugStringW(_msg: *const WCHAR) {}
    pub unsafe fn OpenProcessToken(_p: HANDLE, _a: DWORD, _o: *mut HANDLE) -> BOOL { 0 }
    pub unsafe fn LookupPrivilegeValueW(_s: *const WCHAR, _n: *const WCHAR, _l: *mut LUID) -> BOOL { 0 }
    pub unsafe fn AdjustTokenPrivileges(
        _t: HANDLE, _da: BOOL, _ns: *const TOKEN_PRIVILEGES, _bl: DWORD,
        _prev: *mut TOKEN_PRIVILEGES, _rl: *mut DWORD,
    ) -> BOOL { 0 }
    pub unsafe fn RegOpenKeyExW(_h: HKEY, _s: *const WCHAR, _o: DWORD, _sam: DWORD, _out: *mut HKEY) -> i32 { ERROR_FILE_NOT_FOUND }
    pub unsafe fn RegCreateKeyExW(
        _h: HKEY, _s: *const WCHAR, _r: DWORD, _c: *mut WCHAR, _o: DWORD,
        _sam: DWORD, _sa: *mut c_void, _out: *mut HKEY, _d: *mut DWORD,
    ) -> i32 { ERROR_ACCESS_DENIED }
    pub unsafe fn RegCloseKey(_h: HKEY) -> i32 { ERROR_SUCCESS }
    pub unsafe fn RegFlushKey(_h: HKEY) -> i32 { ERROR_SUCCESS }
    pub unsafe fn RegDeleteKeyW(_h: HKEY, _s: *const WCHAR) -> i32 { ERROR_FILE_NOT_FOUND }
    pub unsafe fn RegDeleteValueW(_h: HKEY, _n: *const WCHAR) -> i32 { ERROR_FILE_NOT_FOUND }
    pub unsafe fn RegEnumKeyExW(
        _h: HKEY, _i: DWORD, _n: *mut WCHAR, _nl: *mut DWORD, _r: *mut DWORD,
        _c: *mut WCHAR, _cl: *mut DWORD, _lw: *mut FILETIME,
    ) -> i32 { ERROR_NO_MORE_ITEMS }
    pub unsafe fn RegEnumValueW(
        _h: HKEY, _i: DWORD, _n: *mut WCHAR, _nl: *mut DWORD, _r: *mut DWORD,
        _t: *mut DWORD, _d: *mut BYTE, _dl: *mut DWORD,
    ) -> i32 { ERROR_NO_MORE_ITEMS }
    pub unsafe fn RegQueryValueExW(
        _h: HKEY, _n: *const WCHAR, _r: *mut DWORD, _t: *mut DWORD, _d: *mut BYTE, _dl: *mut DWORD,
    ) -> i32 { ERROR_FILE_NOT_FOUND }
    pub unsafe fn RegSetValueExW(
        _h: HKEY, _n: *const WCHAR, _r: DWORD, _t: DWORD, _d: *const BYTE, _dl: DWORD,
    ) -> i32 { ERROR_ACCESS_DENIED }
    pub unsafe fn RegQueryInfoKeyW(
        _h: HKEY, _c: *mut WCHAR, _cl: *mut DWORD, _r: *mut DWORD, _sk: *mut DWORD,
        _msk: *mut DWORD, _mc: *mut DWORD, _v: *mut DWORD, _mvn: *mut DWORD,
        _mv: *mut DWORD, _sd: *mut DWORD, _lw: *mut FILETIME,
    ) -> i32 { ERROR_ACCESS_DENIED }
    pub unsafe fn RegSaveKeyW(_h: HKEY, _f: *const WCHAR, _sa: *mut c_void) -> i32 { ERROR_ACCESS_DENIED }
    pub unsafe fn RegLoadKeyW(_h: HKEY, _s: *const WCHAR, _f: *const WCHAR) -> i32 { ERROR_ACCESS_DENIED }
    pub unsafe fn RegUnLoadKeyW(_h: HKEY, _s: *const WCHAR) -> i32 { ERROR_ACCESS_DENIED }
    pub unsafe fn SetupOpenInfFileW(_f: *const WCHAR, _c: *const WCHAR, _s: DWORD, _e: *mut UINT) -> HINF { INVALID_HANDLE_VALUE }
    pub unsafe fn SetupCloseInfFile(_i: HINF) {}
    pub unsafe fn SetupEnumInfSectionsW(_i: HINF, _idx: UINT, _b: *mut WCHAR, _bs: UINT, _r: *mut UINT) -> BOOL { 0 }
    pub unsafe fn SetupFindFirstLineW(_i: HINF, _s: *const WCHAR, _k: *const WCHAR, _c: *mut INFCONTEXT) -> BOOL { 0 }
    pub unsafe fn SetupFindNextMatchLineW(_ci: *const INFCONTEXT, _k: *const WCHAR, _co: *mut INFCONTEXT) -> BOOL { 0 }
    pub unsafe fn SetupGetStringFieldW(_c: *const INFCONTEXT, _i: DWORD, _b: *mut WCHAR, _bs: DWORD, _r: *mut DWORD) -> BOOL { 0 }
    pub unsafe fn SetupGetIntField(_c: *const INFCONTEXT, _i: DWORD, _v: *mut i32) -> BOOL { 0 }
    pub unsafe fn SetupCopyOEMInfW(
        _s: *const WCHAR, _m: *const WCHAR, _mt: DWORD, _cs: DWORD, _d: *mut WCHAR,
        _ds: DWORD, _r: *mut DWORD, _dc: *mut *mut WCHAR,
    ) -> BOOL { 0 }
    pub unsafe fn SetupDiGetClassDevsW(_g: *const c_void, _e: *const WCHAR, _w: HWND, _f: DWORD) -> HDEVINFO { INVALID_HANDLE_VALUE }
    pub unsafe fn SetupDiCreateDeviceInfoList(_g: *const c_void, _w: HWND) -> HDEVINFO { INVALID_HANDLE_VALUE }
    pub unsafe fn SetupDiDestroyDeviceInfoList(_s: HDEVINFO) -> BOOL { 0 }
    pub unsafe fn SetupDiEnumDeviceInfo(_s: HDEVINFO, _i: DWORD, _d: *mut SP_DEVINFO_DATA) -> BOOL { 0 }
    pub unsafe fn SetupDiOpenDeviceInfoW(_s: HDEVINFO, _id: *const WCHAR, _w: HWND, _f: DWORD, _d: *mut SP_DEVINFO_DATA) -> BOOL { 0 }
    pub unsafe fn SetupDiGetDeviceRegistryPropertyW(
        _s: HDEVINFO, _d: *mut SP_DEVINFO_DATA, _p: DWORD, _rt: *mut DWORD,
        _b: *mut BYTE, _bs: DWORD, _r: *mut DWORD,
    ) -> BOOL { 0 }
    pub unsafe fn SetupDiGetDeviceInstanceIdW(_s: HDEVINFO, _d: *mut SP_DEVINFO_DATA, _b: *mut WCHAR, _bc: DWORD, _r: *mut DWORD) -> BOOL { 0 }
    pub unsafe fn SetupDiOpenDevRegKey(_s: HDEVINFO, _d: *mut SP_DEVINFO_DATA, _sc: DWORD, _pr: DWORD, _kt: DWORD, _sam: DWORD) -> HKEY { INVALID_HANDLE_VALUE }
    pub unsafe fn SetupDiSetClassInstallParamsW(_s: HDEVINFO, _d: *mut SP_DEVINFO_DATA, _h: *const SP_CLASSINSTALL_HEADER, _sz: DWORD) -> BOOL { 0 }
    pub unsafe fn SetupDiCallClassInstaller(_f: DWORD, _s: HDEVINFO, _d: *mut SP_DEVINFO_DATA) -> BOOL { 0 }
    pub unsafe fn CM_Get_DevNode_Status(_st: *mut ULONG, _p: *mut ULONG, _d: DWORD, _f: ULONG) -> ULONG { 1 }
    pub unsafe fn CM_Set_DevNode_Problem(_d: DWORD, _p: ULONG, _f: ULONG) -> ULONG { 1 }
    pub unsafe fn CM_Reenumerate_DevNode(_d: DWORD, _f: ULONG) -> ULONG { 1 }
    pub unsafe fn MessageBoxW(_w: HWND, _t: *const WCHAR, _ti: *const WCHAR, _f: UINT) -> i32 { 0 }
    pub unsafe fn ExitWindowsEx(_f: UINT, _r: DWORD) -> BOOL { 0 }
    pub unsafe fn IsUserAnAdmin() -> BOOL { 0 }
    pub unsafe fn SHBrowseForFolderW(_bi: *mut BROWSEINFOW) -> *mut c_void { ptr::null_mut() }
    pub unsafe fn SHGetPathFromIDListW(_pidl: *const c_void, _p: *mut WCHAR) -> BOOL { 0 }
    pub unsafe fn ILFree(_pidl: *mut c_void) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::size_of;

    #[test]
    fn setupapi_and_nt_struct_sizes_match_windows_headers() {
        assert_eq!(size_of::<SP_CLASSINSTALL_HEADER>(), 8);
        assert_eq!(size_of::<SP_PROPCHANGE_PARAMS>(), 20);
        assert_eq!(size_of::<TOKEN_PRIVILEGES>(), 16);
        assert_eq!(core::mem::offset_of!(SP_DEVINFO_DATA, DevInst), 20);
        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(size_of::<SP_DEVINFO_DATA>(), 32);
            assert_eq!(size_of::<INFCONTEXT>(), 24);
            assert_eq!(size_of::<UNICODE_STRING>(), 16);
            assert_eq!(size_of::<OBJECT_ATTRIBUTES>(), 48);
            assert_eq!(size_of::<SYSTEM_INFO>(), 48);
            assert_eq!(size_of::<BROWSEINFOW>(), 64);
        }
        #[cfg(target_pointer_width = "32")]
        {
            assert_eq!(size_of::<SP_DEVINFO_DATA>(), 28);
            assert_eq!(size_of::<INFCONTEXT>(), 16);
            assert_eq!(size_of::<UNICODE_STRING>(), 8);
            assert_eq!(size_of::<OBJECT_ATTRIBUTES>(), 24);
            assert_eq!(size_of::<SYSTEM_INFO>(), 36);
            assert_eq!(size_of::<BROWSEINFOW>(), 32);
        }
    }
}
