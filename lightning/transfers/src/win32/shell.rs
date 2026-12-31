//! Module: lightning.transfers.win32.shell
//! Purpose: Safe RAII wrappers for Win32 Shell, PIDL, HDROP, and ShellExecute APIs.
//! Created: 2026-12-24
//! Architecture: Guarantees DragFinish, ILFree, and CoTaskMemFree on every path.

#![allow(dead_code)]

use super::{com::CoTaskMemWide, ffi, wide, wide_os, Hwnd};
use std::{io, marker::PhantomData, path::{Path, PathBuf}, ptr};

const FOLDERID_DESKTOP: ffi::Guid = ffi::Guid::new(
    0xb4bf_cc3a,
    0xdb2c,
    0x424c,
    [0xb0, 0x29, 0x7f, 0xe9, 0x9a, 0x87, 0xc6, 0x41],
);

/// Borrowed `HDROP` handle valid for lifetime `'a` (clipboard session or STGMEDIUM).
#[derive(Copy, Clone)]
pub struct HdropRef<'a> {
    raw: ffi::Handle,
    _borrow: PhantomData<&'a ()>,
}

impl<'a> HdropRef<'a> {
    pub(crate) fn from_raw(raw: ffi::Handle) -> Option<Self> {
        (!raw.is_null()).then_some(Self {
            raw,
            _borrow: PhantomData,
        })
    }

    pub fn count(self) -> u32 {
        unsafe { ffi::DragQueryFileW(self.raw, u32::MAX, ptr::null_mut(), 0) }
    }

    pub fn file_wide(self, index: u32) -> Option<Vec<u16>> {
        let size = unsafe { ffi::DragQueryFileW(self.raw, index, ptr::null_mut(), 0) };
        if size == 0 || size >= 32768 {
            return None;
        }
        let mut raw = vec![0u16; size as usize + 1];
        let written = unsafe { ffi::DragQueryFileW(self.raw, index, raw.as_mut_ptr(), size + 1) };
        if written != size {
            return None;
        }
        raw.truncate(size as usize);
        Some(raw)
    }

    pub fn collect_paths(self) -> Vec<PathBuf> {
        let count = self.count();
        let mut paths = Vec::with_capacity(count as usize);
        for index in 0..count {
            if let Some(units) = self.file_wide(index) {
                if let Ok(text) = String::from_utf16(&units) {
                    paths.push(PathBuf::from(text));
                }
            }
        }
        paths
    }
}

/// RAII wrapper for a `WM_DROPFILES` `HDROP` handle (`DragFinish` on Drop).
pub struct DropGuard {
    raw: ffi::Handle,
}

impl DropGuard {
    pub(crate) fn from_raw(raw: ffi::Handle) -> Option<Self> {
        (!raw.is_null()).then_some(Self { raw })
    }

    pub fn as_ref(&self) -> HdropRef<'_> {
        HdropRef {
            raw: self.raw,
            _borrow: PhantomData,
        }
    }
}

impl Drop for DropGuard {
    fn drop(&mut self) {
        unsafe {
            ffi::DragFinish(self.raw);
        }
    }
}

pub fn drag_accept_files(window: Hwnd, accept: bool) {
    unsafe {
        ffi::DragAcceptFiles(window.as_raw(), i32::from(accept));
    }
}

pub fn get_drive_type(root_wide: &[u16; 4]) -> u32 {
    unsafe { ffi::GetDriveTypeW(root_wide.as_ptr()) }
}

pub fn shell_execute_wait(
    window: Hwnd,
    verb: &str,
    file: &str,
    parameters: Option<&str>,
    directory: Option<&str>,
    show: i32,
) -> Option<u32> {
    let verb_w = wide(verb);
    let file_w = wide(file);
    let params_w = parameters.map(wide);
    let dir_w = directory.map(wide);
    let mut info = ffi::ShellExecuteInfoW {
        cb_size: std::mem::size_of::<ffi::ShellExecuteInfoW>() as u32,
        f_mask: ffi::SEE_MASK_NOCLOSEPROCESS,
        hwnd: window.as_raw(),
        lp_verb: verb_w.as_ptr(),
        lp_file: file_w.as_ptr(),
        lp_parameters: params_w.as_ref().map_or(ptr::null(), |v| v.as_ptr()),
        lp_directory: dir_w.as_ref().map_or(ptr::null(), |v| v.as_ptr()),
        n_show: show,
        h_inst_app: ptr::null_mut(),
        lp_id_list: ptr::null_mut(),
        lp_class: ptr::null(),
        hkey_class: ptr::null_mut(),
        dw_hot_key: 0,
        h_icon_or_monitor: ptr::null_mut(),
        h_process: ptr::null_mut(),
    };
    if unsafe { ffi::ShellExecuteExW(&mut info) } == 0 {
        return None;
    }
    let mut code = 0u32;
    if !info.h_process.is_null() {
        unsafe {
            ffi::WaitForSingleObject(info.h_process, ffi::INFINITE_WAIT);
            ffi::GetExitCodeProcess(info.h_process, &mut code);
            ffi::CloseHandle(info.h_process);
        }
    }
    Some(code)
}

/// RAII wrapper over a Win32 Shell `PIDL` (`ILCreateFromPathW` / `ILFree`).
pub struct OwnedPidl {
    raw: ffi::Handle,
}

impl OwnedPidl {
    pub fn from_path(path: &Path) -> Option<Self> {
        let wide = wide_os(path.as_os_str());
        let raw = unsafe { ffi::ILCreateFromPathW(wide.as_ptr()) };
        (!raw.is_null()).then_some(Self { raw })
    }

    pub fn as_raw(&self) -> ffi::Handle {
        self.raw
    }

    pub fn as_bytes(&self) -> &[u8] {
        let size = unsafe { ffi::ILGetSize(self.raw) } as usize;
        unsafe { std::slice::from_raw_parts(self.raw.cast::<u8>(), size) }
    }
}

impl Drop for OwnedPidl {
    fn drop(&mut self) {
        unsafe {
            ffi::ILFree(self.raw);
        }
    }
}

/// Resolve the current user's Windows Desktop folder as a UTF-16 code unit vector (without trailing NULs).
pub fn known_desktop_folder_wide() -> io::Result<Vec<u16>> {
    let mut ptr_wide = ptr::null_mut();
    let status = unsafe {
        ffi::SHGetKnownFolderPath(&FOLDERID_DESKTOP, 0, ptr::null_mut(), &mut ptr_wide)
    };
    let guard = CoTaskMemWide::from_raw(ptr_wide);
    if status < 0 {
        return Err(io::Error::other("Could not resolve the Windows desktop folder"));
    }
    let Some(guard) = guard else {
        return Err(io::Error::other("Could not resolve the Windows desktop folder"));
    };
    Ok(guard.to_wide_units())
}

pub fn hide_staging_directory(path: &Path) {
    const FILE_ATTRIBUTE_HIDDEN: u32 = 2;
    unsafe { ffi::SetFileAttributesW(wide_os(path.as_os_str()).as_ptr(), FILE_ATTRIBUTE_HIDDEN) };
}

pub fn clear_readonly(path: &Path) {
    const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
    unsafe { ffi::SetFileAttributesW(wide_os(path.as_os_str()).as_ptr(), FILE_ATTRIBUTE_NORMAL) };
}

/// MoveFileW deliberately refuses to replace a destination that already exists.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    let from = wide_os(from.as_os_str());
    let to = wide_os(to.as_os_str());
    if unsafe { ffi::MoveFileW(from.as_ptr(), to.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn desktop_folder() -> io::Result<PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    Ok(PathBuf::from(OsString::from_wide(&known_desktop_folder_wide()?)))
}

pub fn notify_creation(path: &Path) {
    const SHCNE_CREATE: i32 = 2;
    const SHCNE_MKDIR: i32 = 8;
    const SHCNF_PATHW: u32 = 5;
    let event = if path.is_dir() { SHCNE_MKDIR } else { SHCNE_CREATE };
    let name = wide_os(path.as_os_str());
    unsafe { ffi::SHChangeNotify(event, SHCNF_PATHW, name.as_ptr().cast(), ptr::null()) };
}

pub fn notify_updatedir(path: &Path) {
    const SHCNE_UPDATEDIR: i32 = 0x0000_1000;
    const SHCNF_PATHW: u32 = 0x0005;
    const SHCNF_FLUSHNOWAIT: u32 = 0x3000;
    let name = wide_os(path.as_os_str());
    unsafe {
        ffi::SHChangeNotify(
            SHCNE_UPDATEDIR,
            SHCNF_PATHW | SHCNF_FLUSHNOWAIT,
            name.as_ptr().cast(),
            ptr::null(),
        );
    }
}

#[cfg(test)]
pub fn pidl_bytes_to_path(pidl: &[u8]) -> Option<PathBuf> {
    let mut path = [0u16; 1024];
    let ok = unsafe {
        ffi::SHGetPathFromIDListEx(
            pidl.as_ptr() as ffi::Handle,
            path.as_mut_ptr(),
            path.len() as u32,
            0,
        )
    };
    if ok == 0 {
        return None;
    }
    let end = path.iter().position(|&v| v == 0)?;
    String::from_utf16(&path[..end]).ok().map(PathBuf::from)
}
