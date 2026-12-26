// Module: qemu_lightning.opengl.deployment
// Purpose: Non-reparse file ownership, pure-Rust SHA-256 fingerprinting, PE checks, and deployment path guards.
// Created: 2026-12-25
// Architecture: Replaces deployment.{hpp,cpp} and eliminates bcrypt.h by reusing lightning_protocol::sha256.

use crate::icd_validation::{validate_pe_architecture, Architecture, MAXIMUM_MODULE_BYTES};
use crate::runtime::ScopedHandle;
use crate::win_ffi::{sys, *};
use lightning_protocol::sha256::Sha256;
use std::ffi::c_void;
use std::ptr::{null, null_mut};

pub const DIGEST_BYTES: usize = 32;

pub fn strip_extended_prefix(path: &str) -> &str {
    if let Some(rest) = path.strip_prefix("\\\\?\\") {
        rest
    } else {
        path
    }
}

pub fn final_path(handle: HANDLE) -> Option<String> {
    let mut buf = vec![0u16; 32_768];
    // SAFETY: GetFinalPathNameByHandleW writes into buf up to buf.len() code units.
    let len = unsafe {
        sys::GetFinalPathNameByHandleW(handle, buf.as_mut_ptr(), buf.len() as DWORD, FILE_NAME_NORMALIZED)
    } as usize;
    if len == 0 || len >= buf.len() {
        return None;
    }
    let text = from_wide_slice(&buf[..len]);
    Some(strip_extended_prefix(&text).to_string())
}

pub fn open_non_reparse_file(path_w: &[u16], access: DWORD) -> Option<ScopedHandle> {
    // SAFETY: path_w is NUL-terminated UTF-16.
    let handle = ScopedHandle(unsafe {
        sys::CreateFileW(
            path_w.as_ptr(),
            access,
            FILE_SHARE_READ,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        )
    });
    if !handle.is_valid() {
        return None;
    }
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { sys::GetFileInformationByHandle(handle.0, &mut info) } == FALSE
        || (info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0
    {
        return None;
    }
    Some(handle)
}

pub fn read_bounded_non_reparse_file(path_w: &[u16], max_bytes: usize) -> Option<Vec<u8>> {
    let handle = open_non_reparse_file(path_w, GENERIC_READ)?;
    let mut size = 0i64;
    if unsafe { sys::GetFileSizeEx(handle.0, &mut size) } == FALSE
        || size <= 0
        || (size as usize) > max_bytes
    {
        return None;
    }
    let mut bytes = vec![0u8; size as usize];
    let mut offset = 0usize;
    while offset < bytes.len() {
        let mut read = 0u32;
        let chunk = (bytes.len() - offset).min(65_536) as DWORD;
        if unsafe {
            sys::ReadFile(
                handle.0,
                bytes[offset..].as_mut_ptr().cast::<c_void>(),
                chunk,
                &mut read,
                null_mut(),
            )
        } == FALSE
            || read == 0
        {
            return None;
        }
        offset += read as usize;
    }
    Some(bytes)
}

pub fn matches_architecture(path_w: &[u16], architecture: Architecture) -> bool {
    match read_bounded_non_reparse_file(path_w, MAXIMUM_MODULE_BYTES) {
        Some(bytes) => validate_pe_architecture(&bytes, architecture),
        None => false,
    }
}

pub fn fingerprint(path_w: &[u16]) -> Option<[u8; DIGEST_BYTES]> {
    let handle = open_non_reparse_file(path_w, GENERIC_READ)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65_536];
    loop {
        let mut read = 0u32;
        if unsafe {
            sys::ReadFile(
                handle.0,
                buf.as_mut_ptr().cast::<c_void>(),
                buf.len() as DWORD,
                &mut read,
                null_mut(),
            )
        } == FALSE
        {
            return None;
        }
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read as usize]);
    }
    Some(hasher.finalize())
}

pub fn equal_files(first_w: &[u16], second_w: &[u16]) -> bool {
    match (fingerprint(first_w), fingerprint(second_w)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

pub fn is_under_prefix_ci(path: &str, prefix: &str) -> bool {
    let p_bytes = path.as_bytes();
    let pre_bytes = prefix.as_bytes();
    if p_bytes.len() < pre_bytes.len() {
        return false;
    }
    let eq = p_bytes[..pre_bytes.len()]
        .iter()
        .zip(pre_bytes.iter())
        .all(|(a, b)| a.to_ascii_lowercase() == b.to_ascii_lowercase());
    if !eq {
        return false;
    }
    p_bytes.len() == pre_bytes.len() || p_bytes[pre_bytes.len()] == b'\\'
}

pub fn target_directory(supplied: &str) -> Option<String> {
    if supplied.is_empty() {
        return None;
    }
    let supplied_w = to_wide(supplied);
    let handle = ScopedHandle(unsafe {
        sys::CreateFileW(
            supplied_w.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        )
    });
    if !handle.is_valid() {
        return None;
    }
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { sys::GetFileInformationByHandle(handle.0, &mut info) } == FALSE
        || (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) == 0
        || (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    {
        return None;
    }
    let canonical = final_path(handle.0)?;
    let mut win_buf = [0u16; MAX_PATH];
    let win_len = unsafe { sys::GetWindowsDirectoryW(win_buf.as_mut_ptr(), win_buf.len() as UINT) } as usize;
    if win_len == 0 || win_len >= win_buf.len() {
        return None;
    }
    let win_dir = from_wide_slice(&win_buf[..win_len]);
    if is_under_prefix_ci(&canonical, &win_dir) {
        return None;
    }
    Some(canonical)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_prefix_and_extended_prefix_helpers() {
        assert_eq!(strip_extended_prefix("\\\\?\\C:\\App"), "C:\\App");
        assert_eq!(strip_extended_prefix("C:\\App"), "C:\\App");
        assert!(is_under_prefix_ci("C:\\Windows\\System32", "c:\\windows"));
        assert!(is_under_prefix_ci("C:\\Windows", "c:\\windows"));
        assert!(!is_under_prefix_ci("C:\\WindowsApps\\Game", "c:\\windows"));
    }
}
