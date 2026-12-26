//! Module: lightning.transfers.win32.clipboard
//! Purpose: Safe RAII Win32 clipboard session and format registration wrappers.
//! Created: 2026-12-24
//! Architecture: All clipboard opens close deterministically on Drop; transfers
//! HGLOBAL ownership cleanly via GlobalBuffer.

#![allow(dead_code)]

use super::{ffi, wide, GlobalBuffer, Hwnd};
use std::io;

pub const CF_DIB: u32 = 8;
pub const CF_UNICODETEXT: u32 = 13;
pub const CF_HDROP: u32 = 15;
pub const CF_DIBV5: u32 = 17;

pub fn sequence_number() -> u32 {
    unsafe { ffi::GetClipboardSequenceNumber() }
}

pub fn register_format(name: &str) -> u32 {
    let name = wide(name);
    unsafe { ffi::RegisterClipboardFormatW(name.as_ptr()) }
}

pub fn is_format_available(format: u32) -> bool {
    format != 0 && unsafe { ffi::IsClipboardFormatAvailable(format) } != 0
}

/// RAII Win32 clipboard lock (`OpenClipboard` / `CloseClipboard`).
pub struct ClipboardSession {
    _private: (),
}

impl ClipboardSession {
    pub fn open(window: Hwnd) -> io::Result<Self> {
        if unsafe { ffi::OpenClipboard(window.as_raw()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { _private: () })
    }

    pub fn is_empty(&self) -> io::Result<bool> {
        unsafe {
            ffi::SetLastError(0);
            if ffi::EnumClipboardFormats(0) == 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() != Some(0) {
                    return Err(error);
                }
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn is_available(&self, format: u32) -> bool {
        is_format_available(format)
    }

    pub fn read_bytes(&self, format: u32, limit: usize) -> io::Result<Option<Vec<u8>>> {
        if !self.is_available(format) {
            return Ok(None);
        }
        let data = unsafe { ffi::GetClipboardData(format) };
        if data.is_null() {
            return Err(io::Error::last_os_error());
        }
        unsafe { super::read_global_bytes(data, limit) }
    }

    /// Borrow the clipboard-owned `CF_HDROP` handle while this session is open.
    pub fn raw_hdrop(&self) -> Option<super::shell::HdropRef<'_>> {
        if !self.is_available(CF_HDROP) {
            return None;
        }
        let data = unsafe { ffi::GetClipboardData(CF_HDROP) };
        super::shell::HdropRef::from_raw(data)
    }

    pub fn empty(&self) -> io::Result<()> {
        if unsafe { ffi::EmptyClipboard() } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// Transfer `buffer` ownership to the Windows clipboard for `format`.
    /// On failure, `buffer` is freed automatically on Drop.
    pub fn set_buffer(&self, format: u32, buffer: GlobalBuffer) -> io::Result<()> {
        let raw = buffer.as_raw();
        if unsafe { ffi::SetClipboardData(format, raw) }.is_null() {
            return Err(io::Error::last_os_error());
        }
        // Ownership transferred to the OS clipboard; do not GlobalFree.
        let _ = buffer.into_raw();
        Ok(())
    }
}

impl Drop for ClipboardSession {
    fn drop(&mut self) {
        unsafe {
            ffi::CloseClipboard();
        }
    }
}
