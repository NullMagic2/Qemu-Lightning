//! Module: lightning.transfers.win32.ffi
//! Purpose: Single audited registry of all Win32/COM extern "system" declarations and ABI types.
//! Created: 2026-12-24
//! Architecture: No other file in lightning/transfers/src/ may declare extern "system" blocks.

#![allow(dead_code)]

use std::ffi::c_void;

pub type Handle = *mut c_void;
pub type Hr = i32;
pub type OutHandle = *mut Handle;

pub const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
pub const HWND_TOPMOST: Handle = -1isize as Handle;
pub const HWND_MESSAGE: Handle = -3isize as Handle;
pub const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: Handle = -4isize as Handle;

pub const HKEY_CURRENT_USER: Handle = 0x8000_0001u32 as i32 as isize as Handle;
pub const HKEY_LOCAL_MACHINE: Handle = 0x8000_0002u32 as i32 as isize as Handle;

pub const ERROR_FILE_NOT_FOUND: i32 = 2;
pub const ERROR_NO_MORE_FILES: u32 = 18;
pub const ERROR_INVALID_PARAMETER: i32 = 87;
pub const ERROR_ALREADY_EXISTS: u32 = 183;

pub const WAIT_OBJECT_0: u32 = 0;
pub const WAIT_ABANDONED: u32 = 0x80;
pub const WAIT_FAILED: u32 = u32::MAX;

pub const GMEM_MOVEABLE: u32 = 0x0002;
pub const GMEM_ZEROINIT: u32 = 0x0040;
pub const GHND: u32 = GMEM_MOVEABLE | GMEM_ZEROINIT;

pub const S_OK: Hr = 0;
pub const S_FALSE: Hr = 1;
pub const E_NOTIMPL: Hr = 0x8000_4001u32 as i32;
pub const E_NOINTERFACE: Hr = 0x8000_4002u32 as i32;
pub const E_POINTER: Hr = 0x8000_4003u32 as i32;
pub const E_OUTOFMEMORY: Hr = 0x8007_000eu32 as i32;
pub const STG_E_INVALIDFUNCTION: Hr = 0x8003_0001u32 as i32;
pub const STG_E_ACCESSDENIED: Hr = 0x8003_0005u32 as i32;
pub const STG_E_READFAULT: Hr = 0x8003_001eu32 as i32;
pub const HRESULT_ERROR_CANCELLED: Hr = 0x8007_04c7u32 as i32;
pub const OLE_E_ADVISENOTSUPPORTED: Hr = 0x8004_0003u32 as i32;
pub const DV_E_FORMATETC: Hr = 0x8004_0064u32 as i32;
pub const DV_E_LINDEX: Hr = 0x8004_0068u32 as i32;
pub const DATA_S_SAMEFORMATETC: Hr = 0x0004_0130;
pub const DRAGDROP_S_DROP: Hr = 0x0004_0100;
pub const DRAGDROP_S_CANCEL: Hr = 0x0004_0101;
pub const DRAGDROP_S_USEDEFAULTCURSORS: Hr = 0x0004_0102;

pub const TYMED_HGLOBAL: u32 = 1;
pub const TYMED_ISTREAM: u32 = 4;
pub const STGTY_STREAM: u32 = 2;
pub const STREAM_SEEK_SET: u32 = 0;
pub const STREAM_SEEK_CUR: u32 = 1;
pub const STREAM_SEEK_END: u32 = 2;

pub const GR_GDIOBJECTS: u32 = 0;

#[repr(C)]
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct Guid {
    pub a: u32,
    pub b: u16,
    pub c: u16,
    pub d: [u8; 8],
}

impl Guid {
    pub const fn new(a: u32, b: u16, c: u16, d: [u8; 8]) -> Self {
        Self { a, b, c, d }
    }

    pub const fn ole_iid(a: u32) -> Self {
        Self {
            a,
            b: 0,
            c: 0,
            d: [0xc0, 0, 0, 0, 0, 0, 0, 0x46],
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Copy, Clone, Default, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
#[derive(Default)]
pub struct MonitorInfo {
    pub size: u32,
    pub monitor: Rect,
    pub work: Rect,
    pub flags: u32,
}

#[repr(C)]
pub struct WindowClassW {
    pub style: u32,
    pub procedure: Option<unsafe extern "system" fn(Handle, u32, usize, isize) -> isize>,
    pub class_extra: i32,
    pub window_extra: i32,
    pub instance: Handle,
    pub icon: Handle,
    pub cursor: Handle,
    pub background: Handle,
    pub menu: *const u16,
    pub name: *const u16,
}

#[repr(C)]
pub struct Msg {
    pub window: Handle,
    pub message: u32,
    pub wparam: usize,
    pub lparam: isize,
    pub time: u32,
    pub point: Point,
    pub private: u32,
}

#[repr(C)]
pub struct BitmapInfo {
    pub size: u32,
    pub width: i32,
    pub height: i32,
    pub planes: u16,
    pub bits: u16,
    pub compression: u32,
    pub image: u32,
    pub x: i32,
    pub y: i32,
    pub used: u32,
    pub important: u32,
    pub colors: [u32; 1],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct KeyboardInput {
    pub key: u16,
    pub scan: u16,
    pub flags: u32,
    pub time: u32,
    pub extra: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MouseInput {
    pub x: i32,
    pub y: i32,
    pub data: u32,
    pub flags: u32,
    pub time: u32,
    pub extra: usize,
}

#[repr(C)]
pub union InputData {
    pub key: KeyboardInput,
    pub mouse: MouseInput,
}

#[repr(C)]
pub struct InputEvent {
    pub kind: u32,
    pub data: InputData,
}

#[repr(C)]
#[derive(Default)]
pub struct BasicLimits {
    pub process_time: i64,
    pub job_time: i64,
    pub flags: u32,
    pub minimum_working_set: usize,
    pub maximum_working_set: usize,
    pub active_processes: u32,
    pub affinity: usize,
    pub priority: u32,
    pub scheduling: u32,
}

#[repr(C)]
#[derive(Default)]
pub struct ExtendedLimits {
    pub basic: BasicLimits,
    pub io: [u64; 6],
    pub process_memory: usize,
    pub job_memory: usize,
    pub peak_process_memory: usize,
    pub peak_job_memory: usize,
}

pub const PROCESS_NAME_CHARACTERS: usize = 260;

#[repr(C)]
pub struct ProcessEntryW {
    pub size: u32,
    pub usage: u32,
    pub process: u32,
    pub heap: usize,
    pub module: u32,
    pub threads: u32,
    pub parent: u32,
    pub priority: i32,
    pub flags: u32,
    pub name: [u16; PROCESS_NAME_CHARACTERS],
}

#[repr(C)]
#[derive(Copy, Clone)]
pub struct FormatEtc {
    pub format: u16,
    pub target: Handle,
    pub aspect: u32,
    pub index: i32,
    pub medium: u32,
}

#[repr(C)]
pub struct StgMediumRaw {
    pub kind: u32,
    pub handle: Handle,
    pub owner: Handle,
}

#[repr(C)]
pub struct StatStg {
    pub name: *mut u16,
    pub kind: u32,
    pub _pad0: u32,
    pub size: u64,
    pub mtime: [u32; 2],
    pub ctime: [u32; 2],
    pub atime: [u32; 2],
    pub mode: u32,
    pub locks_supported: u32,
    pub clsid: Guid,
    pub state_bits: u32,
    pub reserved: u32,
}

const _: () = assert!(std::mem::size_of::<StatStg>() == 80);

#[link(name = "kernel32")]
extern "system" {
    pub fn MoveFileW(existing: *const u16, new: *const u16) -> i32;
    pub fn SetFileAttributesW(path: *const u16, attributes: u32) -> i32;
    pub fn GetLastError() -> u32;
    pub fn SetLastError(code: u32);
    pub fn CloseHandle(handle: Handle) -> i32;
    pub fn GetModuleHandleW(name: *const u16) -> Handle;
    pub fn GetCurrentProcess() -> Handle;
    pub fn GetCurrentProcessId() -> u32;
    pub fn GetProcessHandleCount(process: Handle, count: *mut u32) -> i32;
    pub fn OpenProcess(access: u32, inherit: i32, id: u32) -> Handle;
    pub fn QueryFullProcessImageNameW(
        process: Handle,
        flags: u32,
        name: *mut u16,
        length: *mut u32,
    ) -> i32;
    pub fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
    pub fn GetExitCodeProcess(process: Handle, exit_code: *mut u32) -> i32;
    pub fn CreateMutexW(attributes: Handle, owner: i32, name: *const u16) -> Handle;
    pub fn ReleaseMutex(handle: Handle) -> i32;
    pub fn CreateJobObjectW(attributes: Handle, name: *const u16) -> Handle;
    pub fn SetInformationJobObject(job: Handle, class: u32, info: Handle, size: u32) -> i32;
    pub fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
    pub fn CreateToolhelp32Snapshot(flags: u32, process: u32) -> Handle;
    pub fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntryW) -> i32;
    pub fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntryW) -> i32;
    pub fn GetDriveTypeW(root: *const u16) -> u32;
    pub fn GlobalAlloc(flags: u32, bytes: usize) -> Handle;
    pub fn GlobalSize(memory: Handle) -> usize;
    pub fn GlobalLock(memory: Handle) -> Handle;
    pub fn GlobalUnlock(memory: Handle) -> i32;
    pub fn GlobalFree(memory: Handle) -> Handle;
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Luid {
    pub low_part: u32,
    pub high_part: i32,
}

/// Exact 72-byte `DISPLAYCONFIG_PATH_INFO` prefix (`sourceInfo.adapterId` + `sourceInfo.id`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DisplayConfigPathInfo {
    pub source_adapter_id: Luid,
    pub source_id: u32,
    pub _rest: [u8; 60],
}

impl Default for DisplayConfigPathInfo {
    fn default() -> Self {
        Self {
            source_adapter_id: Luid::default(),
            source_id: 0,
            _rest: [0; 60],
        }
    }
}

/// Exact 64-byte `DISPLAYCONFIG_MODE_INFO` storage.
#[repr(C, align(8))]
#[derive(Clone, Copy)]
pub struct DisplayConfigModeInfo {
    pub _raw: [u8; 64],
}

impl Default for DisplayConfigModeInfo {
    fn default() -> Self {
        Self { _raw: [0; 64] }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DisplayConfigDeviceInfoHeader {
    pub kind: i32,
    pub size: u32,
    pub adapter_id: Luid,
    pub id: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DisplayConfigSourceDpiScaleGet {
    pub header: DisplayConfigDeviceInfoHeader,
    pub min_scale_rel: i32,
    pub cur_scale_rel: i32,
    pub max_scale_rel: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DisplayConfigSourceDpiScaleSet {
    pub header: DisplayConfigDeviceInfoHeader,
    pub scale_rel: i32,
}

#[repr(C)]
pub struct DisplayDeviceW {
    pub size: u32,
    pub name: [u16; 32],
    pub description: [u16; 128],
    pub flags: u32,
    pub id: [u16; 128],
    pub key: [u16; 128],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PositionMode {
    pub x: i32,
    pub y: i32,
    pub orientation: u32,
    pub fixed_output: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DevModeW {
    pub device: [u16; 32],
    pub spec: u16,
    pub version: u16,
    pub size: u16,
    pub extra: u16,
    pub fields: u32,
    pub position: PositionMode,
    pub color: i16,
    pub duplex: i16,
    pub y_resolution: i16,
    pub tt_option: i16,
    pub collate: i16,
    pub form: [u16; 32],
    pub log_pixels: u16,
    pub bits: u32,
    pub width: u32,
    pub height: u32,
    pub flags: u32,
    pub frequency: u32,
    pub icm_method: u32,
    pub icm_intent: u32,
    pub media: u32,
    pub dither: u32,
    pub reserved_one: u32,
    pub reserved_two: u32,
    pub panning_width: u32,
    pub panning_height: u32,
}

const _: () = assert!(std::mem::size_of::<DisplayDeviceW>() == 840);
const _: () = assert!(std::mem::size_of::<DevModeW>() == 220);

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SystemCodeIntegrityInfo {
    pub length: u32,
    pub options: u32,
}

#[link(name = "dwmapi")]
extern "system" {
    pub fn DwmGetWindowAttribute(window: Handle, attr: u32, value: Handle, size: u32) -> Hr;
}

#[link(name = "user32")]
extern "system" {
    pub fn RegisterClassW(class: *const WindowClassW) -> u16;
    pub fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Handle,
        menu: Handle,
        instance: Handle,
        param: Handle,
    ) -> Handle;
    pub fn DestroyWindow(window: Handle) -> i32;
    pub fn DefWindowProcW(window: Handle, message: u32, wparam: usize, lparam: isize) -> isize;
    pub fn ShowWindow(window: Handle, command: i32) -> i32;
    pub fn UpdateWindow(window: Handle) -> i32;
    pub fn GetMessageW(message: *mut Msg, window: Handle, min: u32, max: u32) -> i32;
    pub fn PeekMessageW(
        message: *mut Msg,
        window: Handle,
        min: u32,
        max: u32,
        remove: u32,
    ) -> i32;
    pub fn TranslateMessage(message: *const Msg) -> i32;
    pub fn DispatchMessageW(message: *const Msg) -> isize;
    pub fn PostMessageW(window: Handle, message: u32, wparam: usize, lparam: isize) -> i32;
    pub fn SendMessageTimeoutW(
        window: Handle,
        message: u32,
        wparam: usize,
        lparam: isize,
        flags: u32,
        timeout: u32,
        result: *mut usize,
    ) -> isize;
    pub fn PostQuitMessage(code: i32);
    pub fn SetWindowLongPtrW(window: Handle, index: i32, value: isize) -> isize;
    pub fn GetWindowLongPtrW(window: Handle, index: i32) -> isize;
    pub fn GetClassLongPtrW(window: Handle, index: i32) -> usize;
    pub fn DrawIconEx(
        dc: Handle,
        x: i32,
        y: i32,
        icon: Handle,
        width: i32,
        height: i32,
        step: u32,
        flicker_free: Handle,
        flags: u32,
    ) -> i32;
    pub fn DestroyIcon(icon: Handle) -> i32;
    pub fn SetWindowTextW(window: Handle, text: *const u16) -> i32;
    pub fn GetWindowTextW(window: Handle, text: *mut u16, size: i32) -> i32;
    pub fn GetClassNameW(window: Handle, name: *mut u16, length: i32) -> i32;
    pub fn SetTimer(window: Handle, id: usize, milliseconds: u32, callback: Handle) -> usize;
    pub fn LoadCursorW(instance: Handle, name: *const u16) -> Handle;
    pub fn MessageBoxW(window: Handle, text: *const u16, title: *const u16, flags: u32) -> i32;
    pub fn FindWindowW(class: *const u16, title: *const u16) -> Handle;
    pub fn FindWindowExW(
        parent: Handle,
        after: Handle,
        class: *const u16,
        title: *const u16,
    ) -> Handle;
    pub fn EnumWindows(
        callback: unsafe extern "system" fn(Handle, isize) -> i32,
        data: isize,
    ) -> i32;
    pub fn IsWindowVisible(window: Handle) -> i32;
    pub fn IsZoomed(window: Handle) -> i32;
    pub fn IsIconic(window: Handle) -> i32;
    pub fn IsHungAppWindow(window: Handle) -> i32;
    pub fn GetWindowThreadProcessId(window: Handle, process: *mut u32) -> u32;
    pub fn GetWindowRect(window: Handle, rect: *mut Rect) -> i32;
    pub fn GetClientRect(window: Handle, rect: *mut Rect) -> i32;
    pub fn ClientToScreen(window: Handle, point: *mut Point) -> i32;
    pub fn SetWindowPos(
        window: Handle,
        after: Handle,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> i32;
    pub fn SetLayeredWindowAttributes(window: Handle, color: u32, alpha: u8, flags: u32) -> i32;
    pub fn GetShellWindow() -> Handle;
    pub fn GetDesktopWindow() -> Handle;
    pub fn GetForegroundWindow() -> Handle;
    pub fn SetForegroundWindow(window: Handle) -> i32;
    pub fn GetWindow(window: Handle, command: u32) -> Handle;
    pub fn GetAncestor(window: Handle, flag: u32) -> Handle;
    pub fn IsChild(parent: Handle, child: Handle) -> i32;
    pub fn MonitorFromWindow(window: Handle, flags: u32) -> Handle;
    pub fn GetMonitorInfoW(monitor: Handle, info: *mut MonitorInfo) -> i32;
    pub fn WindowFromPoint(point: Point) -> Handle;
    pub fn GetCursorPos(point: *mut Point) -> i32;
    pub fn SetCursorPos(x: i32, y: i32) -> i32;
    pub fn GetSystemMetrics(index: i32) -> i32;
    pub fn GetDpiForWindow(window: Handle) -> u32;
    pub fn GetSystemMetricsForDpi(index: i32, dpi: u32) -> i32;
    pub fn GetDisplayConfigBufferSizes(
        flags: u32,
        num_path_array_elements: *mut u32,
        num_mode_info_array_elements: *mut u32,
    ) -> i32;
    pub fn QueryDisplayConfig(
        flags: u32,
        num_path_array_elements: *mut u32,
        path_array: *mut DisplayConfigPathInfo,
        num_mode_info_array_elements: *mut u32,
        mode_info_array: *mut DisplayConfigModeInfo,
        current_topology_id: *mut u32,
    ) -> i32;
    pub fn DisplayConfigGetDeviceInfo(request_packet: *mut DisplayConfigDeviceInfoHeader) -> i32;
    pub fn DisplayConfigSetDeviceInfo(set_packet: *const DisplayConfigDeviceInfoHeader) -> i32;
    pub fn EnumDisplayDevicesW(
        device: *const u16,
        index: u32,
        info: *mut DisplayDeviceW,
        flags: u32,
    ) -> i32;
    pub fn EnumDisplaySettingsExW(
        device: *const u16,
        index: u32,
        mode: *mut DevModeW,
        flags: u32,
    ) -> i32;
    pub fn ChangeDisplaySettingsExW(
        device: *const u16,
        mode: *const DevModeW,
        window: Handle,
        flags: u32,
        data: Handle,
    ) -> i32;
    pub fn GetAsyncKeyState(key: i32) -> i16;
    pub fn SendInput(count: u32, input: *const InputEvent, size: i32) -> u32;
    pub fn SetThreadDpiAwarenessContext(context: Handle) -> Handle;
    pub fn GetDC(window: Handle) -> Handle;
    pub fn ReleaseDC(window: Handle, dc: Handle) -> i32;
    pub fn PrintWindow(window: Handle, dc: Handle, flags: u32) -> i32;
    pub fn GetGuiResources(process: Handle, flags: u32) -> u32;
    pub fn AddClipboardFormatListener(window: Handle) -> i32;
    pub fn RemoveClipboardFormatListener(window: Handle) -> i32;
    pub fn GetClipboardSequenceNumber() -> u32;
    pub fn OpenClipboard(window: Handle) -> i32;
    pub fn CloseClipboard() -> i32;
    pub fn IsClipboardFormatAvailable(format: u32) -> i32;
    pub fn GetClipboardData(format: u32) -> Handle;
    pub fn EnumClipboardFormats(format: u32) -> u32;
    pub fn EmptyClipboard() -> i32;
    pub fn SetClipboardData(format: u32, data: Handle) -> Handle;
    pub fn RegisterClipboardFormatW(name: *const u16) -> u32;
}

#[link(name = "gdi32")]
extern "system" {
    pub fn GdiFlush() -> i32;
    pub fn CreateCompatibleDC(dc: Handle) -> Handle;
    pub fn DeleteDC(dc: Handle) -> i32;
    pub fn CreateDIBSection(
        dc: Handle,
        info: *const BitmapInfo,
        usage: u32,
        bits: *mut Handle,
        section: Handle,
        offset: u32,
    ) -> Handle;
    pub fn SelectObject(dc: Handle, object: Handle) -> Handle;
    pub fn DeleteObject(object: Handle) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    pub fn RegOpenKeyExW(
        root: Handle,
        name: *const u16,
        options: u32,
        access: u32,
        key: *mut Handle,
    ) -> i32;
    pub fn RegCreateKeyExW(
        root: Handle,
        name: *const u16,
        reserved: u32,
        class: *mut u16,
        options: u32,
        access: u32,
        security: Handle,
        key: *mut Handle,
        disposition: *mut u32,
    ) -> i32;
    pub fn RegQueryValueExW(
        key: Handle,
        name: *const u16,
        reserved: *mut u32,
        kind: *mut u32,
        bytes: *mut u8,
        size: *mut u32,
    ) -> i32;
    pub fn RegSetValueExW(
        key: Handle,
        name: *const u16,
        reserved: u32,
        kind: u32,
        bytes: *const u8,
        size: u32,
    ) -> i32;
    pub fn RegDeleteValueW(key: Handle, name: *const u16) -> i32;
    pub fn RegEnumKeyExW(
        key: Handle,
        index: u32,
        name: *mut u16,
        name_len: *mut u32,
        reserved: *mut u32,
        class: *mut u16,
        class_len: *mut u32,
        last_write: Handle,
    ) -> i32;
    pub fn RegCloseKey(key: Handle) -> i32;
    pub fn OpenProcessToken(process: Handle, desired_access: u32, token: *mut Handle) -> i32;
    pub fn GetTokenInformation(
        token: Handle,
        class: u32,
        info: Handle,
        info_length: u32,
        return_length: *mut u32,
    ) -> i32;
}

#[link(name = "ntdll")]
extern "system" {
    pub fn NtQuerySystemInformation(
        class: i32,
        info: *mut SystemCodeIntegrityInfo,
        info_length: u32,
        return_length: *mut u32,
    ) -> i32;
}

#[link(name = "crypt32")]
extern "system" {
    pub fn CertOpenStore(
        store_provider: *const u8,
        encoding: u32,
        crypt_prov: usize,
        flags: u32,
        para: *const c_void,
    ) -> Handle;
    pub fn CertAddEncodedCertificateToStore(
        store: Handle,
        cert_encoding: u32,
        cert_encoded: *const u8,
        cert_len: u32,
        add_disposition: u32,
        cert_context: *mut Handle,
    ) -> i32;
    pub fn CertCloseStore(store: Handle, flags: u32) -> i32;
}

pub const SEE_MASK_NOCLOSEPROCESS: u32 = 0x0000_0040;
pub const INFINITE_WAIT: u32 = 0xFFFF_FFFF;

#[repr(C)]
pub struct ShellExecuteInfoW {
    pub cb_size: u32,
    pub f_mask: u32,
    pub hwnd: Handle,
    pub lp_verb: *const u16,
    pub lp_file: *const u16,
    pub lp_parameters: *const u16,
    pub lp_directory: *const u16,
    pub n_show: i32,
    pub h_inst_app: Handle,
    pub lp_id_list: Handle,
    pub lp_class: *const u16,
    pub hkey_class: Handle,
    pub dw_hot_key: u32,
    pub h_icon_or_monitor: Handle,
    pub h_process: Handle,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<ShellExecuteInfoW>() == 112);

#[link(name = "shell32")]
extern "system" {
    pub fn DragAcceptFiles(window: Handle, accept: i32);
    pub fn DragQueryFileW(drop: Handle, index: u32, path: *mut u16, length: u32) -> u32;
    pub fn DragFinish(drop: Handle);
    pub fn ExtractIconExW(
        file: *const u16,
        index: i32,
        large: *mut Handle,
        small: *mut Handle,
        count: u32,
    ) -> u32;
    pub fn ShellExecuteW(
        window: Handle,
        operation: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show: i32,
    ) -> isize;
    pub fn ShellExecuteExW(info: *mut ShellExecuteInfoW) -> i32;
    pub fn SHCreateStdEnumFmtEtc(count: u32, formats: *const FormatEtc, out: OutHandle) -> Hr;
    pub fn SHSimpleIDListFromPath(path: *const u16) -> Handle;
    pub fn SHCreateItemFromIDList(pidl: Handle, riid: *const Guid, out: OutHandle) -> Hr;
    pub fn ILCreateFromPathW(path: *const u16) -> Handle;
    pub fn ILGetSize(pidl: Handle) -> u32;
    pub fn ILFree(pidl: Handle);
    pub fn SHGetKnownFolderPath(
        folder: *const Guid,
        flags: u32,
        token: Handle,
        path: *mut *mut u16,
    ) -> Hr;
    pub fn SHChangeNotify(event: i32, flags: u32, item: *const c_void, other: *const c_void);
    pub fn SHGetDesktopFolder(out: OutHandle) -> Hr;
    pub fn SHBindToObject(
        psf: Handle,
        pidl: Handle,
        pbc: Handle,
        riid: *const Guid,
        out: OutHandle,
    ) -> Hr;
    #[cfg(test)]
    pub fn SHGetPathFromIDListEx(pidl: Handle, path: *mut u16, length: u32, flags: u32) -> i32;
}

#[link(name = "ole32")]
extern "system" {
    pub fn CoInitializeEx(reserved: Handle, mode: u32) -> Hr;
    pub fn CoUninitialize();
    pub fn CoCreateInstance(
        class: *const Guid,
        outer: Handle,
        context: u32,
        iid: *const Guid,
        result: OutHandle,
    ) -> Hr;
    pub fn CoTaskMemAlloc(bytes: usize) -> Handle;
    pub fn CoTaskMemFree(memory: Handle);
    pub fn OleInitialize(reserved: Handle) -> Hr;
    pub fn OleUninitialize();
    pub fn OleSetClipboard(data: Handle) -> Hr;
    pub fn OleIsCurrentClipboard(data: Handle) -> Hr;
    pub fn OleFlushClipboard() -> Hr;
    pub fn RegisterDragDrop(window: Handle, target: Handle) -> Hr;
    pub fn RevokeDragDrop(window: Handle) -> Hr;
    pub fn ReleaseStgMedium(medium: *mut StgMediumRaw);
    pub fn DoDragDrop(data: Handle, source: Handle, allowed: u32, effect: *mut u32) -> Hr;
}

#[link(name = "shlwapi")]
extern "system" {
    pub fn SHCreateMemStream(initial: *const u8, length: u32) -> Handle;
    pub fn IStream_Size(stream: Handle, size: *mut u64) -> Hr;
    pub fn IStream_Reset(stream: Handle) -> Hr;
    pub fn IStream_Read(stream: Handle, data: *mut u8, size: u32) -> Hr;
}

#[link(name = "windowscodecs")]
extern "system" {
    pub fn WICConvertBitmapSource(format: *const Guid, source: Handle, result: OutHandle) -> Hr;
}
