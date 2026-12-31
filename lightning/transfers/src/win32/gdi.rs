//! Module: lightning.transfers.win32.gdi
//! Purpose: Safe RAII wrappers for Win32 device contexts and DIB capture surfaces.
//! Created: 2026-12-24
//! Architecture: Guarantees ReleaseDC, SelectObject restore, DeleteObject, and DeleteDC
//! on every exit path.

#![allow(dead_code)]

use super::{ffi, Hwnd};
use std::{io, ptr};

/// RAII wrapper over `GetDC` / `ReleaseDC`.
pub struct WindowDc {
    window: Hwnd,
    dc: ffi::Handle,
}

impl WindowDc {
    pub fn acquire(window: Hwnd) -> io::Result<Self> {
        let dc = unsafe { ffi::GetDC(window.as_raw()) };
        if dc.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { window, dc })
    }

    pub fn create_compatible(&self) -> io::Result<ScopedDc> {
        let dc = unsafe { ffi::CreateCompatibleDC(self.dc) };
        if dc.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(ScopedDc { dc })
    }
}

impl Drop for WindowDc {
    fn drop(&mut self) {
        unsafe {
            ffi::ReleaseDC(self.window.as_raw(), self.dc);
        }
    }
}

/// RAII wrapper over a memory device context (`CreateCompatibleDC` / `DeleteDC`).
pub struct ScopedDc {
    dc: ffi::Handle,
}

impl ScopedDc {
    pub fn new_compatible_with_screen() -> io::Result<Self> {
        let screen = WindowDc::acquire(Hwnd::NULL)?;
        screen.create_compatible()
    }

    pub fn as_raw(&self) -> ffi::Handle {
        self.dc
    }
}

impl Drop for ScopedDc {
    fn drop(&mut self) {
        unsafe {
            ffi::DeleteDC(self.dc);
        }
    }
}

/// Safe 32-bpp top-down BGRA DIB capture surface backed by a `ScopedDc`.
pub struct DibSurface {
    dc: ScopedDc,
    bitmap: ffi::Handle,
    previous: ffi::Handle,
    bits: *const u8,
    width: i32,
    height: i32,
}

impl DibSurface {
    pub fn new(window: Hwnd, width: i32, height: i32) -> io::Result<Self> {
        if width <= 0 || height <= 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid DIB surface dimensions",
            ));
        }
        let dc = {
            let screen = WindowDc::acquire(window)?;
            screen.create_compatible()?
        };
        let info = ffi::BitmapInfo {
            size: 40,
            width,
            height: -height,
            planes: 1,
            bits: 32,
            compression: 0,
            image: 0,
            x: 0,
            y: 0,
            used: 0,
            important: 0,
            colors: [0],
        };
        let mut bits = ptr::null_mut();
        let bitmap =
            unsafe { ffi::CreateDIBSection(dc.as_raw(), &info, 0, &mut bits, ptr::null_mut(), 0) };
        if bitmap.is_null() || bits.is_null() {
            if !bitmap.is_null() {
                unsafe {
                    ffi::DeleteObject(bitmap);
                }
            }
            return Err(io::Error::last_os_error());
        }
        let previous = unsafe { ffi::SelectObject(dc.as_raw(), bitmap) };
        Ok(Self {
            dc,
            bitmap,
            previous,
            bits: bits.cast::<u8>(),
            width,
            height,
        })
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn clear(&mut self) {
        let len = (self.width as usize) * (self.height as usize) * 4;
        unsafe {
            std::ptr::write_bytes(self.bits as *mut u8, 0, len);
        }
    }

    pub fn draw_icon(&mut self, icon: ffi::Handle) -> bool {
        const DI_NORMAL: u32 = 0x0003;
        unsafe {
            let ok = ffi::DrawIconEx(
                self.dc.as_raw(),
                0,
                0,
                icon,
                self.width,
                self.height,
                0,
                ptr::null_mut(),
                DI_NORMAL,
            ) != 0;
            ffi::GdiFlush() != 0 && ok
        }
    }

    pub fn print_window(&mut self, window: Hwnd, flags: u32) -> bool {
        // SAFETY: the DC owns a selected DIB throughout both calls. Flush
        // batched GDI writes before the encoder reads its memory directly.
        unsafe {
            let ok = ffi::PrintWindow(window.as_raw(), self.dc.as_raw(), flags) != 0;
            ffi::GdiFlush() != 0 && ok
        }
    }

    pub fn bgra_pixels(&self) -> &[u8] {
        let len = (self.width as usize) * (self.height as usize) * 4;
        unsafe { std::slice::from_raw_parts(self.bits, len) }
    }
}

impl Drop for DibSurface {
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_null() {
                ffi::SelectObject(self.dc.as_raw(), self.previous);
            }
            if !self.bitmap.is_null() {
                ffi::DeleteObject(self.bitmap);
            }
        }
        // `self.dc` drops after restoring and deleting the selected bitmap.
    }
}
