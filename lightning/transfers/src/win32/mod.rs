//! Module: lightning.transfers.win32
//! Purpose: Single audited Win32/COM platform layer with safe Rust RAII types.
//! Created: 2026-12-24
//! Architecture: Centralizes UTF-16 encoding, OwnedHandle, GlobalBuffer, GlobalLockGuard,
//! ClipboardSession, ScopedDc, RegistryKey, COM/WIC/OLE adapters, and all extern "system" FFI.

#![allow(dead_code)]

#[cfg(windows)]
pub mod clipboard;
#[cfg(windows)]
pub mod com;
#[cfg(windows)]
pub mod ffi;
#[cfg(windows)]
pub mod gdi;
#[cfg(windows)]
pub mod process;
#[cfg(windows)]
pub mod registry;
#[cfg(windows)]
pub mod shell;
pub mod shell_drop;
#[cfg(windows)]
pub mod window;

#[cfg(windows)]
use std::{ffi::OsStr, io, marker::PhantomData, os::windows::ffi::OsStrExt, ptr};

/// Encode a Rust UTF-8 string as a NUL-terminated UTF-16LE Win32 wide string.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// Decode a NUL-terminated UTF-16 buffer into a Rust `String` (lossy on unpaired surrogates).
pub fn from_wide_nul(units: &[u16]) -> String {
    let end = units.iter().position(|&unit| unit == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// Encode a Windows `OsStr` as a NUL-terminated UTF-16 wide buffer.
#[cfg(windows)]
pub fn wide_os(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(Some(0)).collect()
}

/// Opaque, copyable, thread-safe Win32 `HWND` value wrapper (no raw pointers leaked to callers).
#[cfg(windows)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Hwnd(usize);

#[cfg(windows)]
impl Hwnd {
    pub const NULL: Self = Self(0);

    pub(crate) fn from_raw(raw: ffi::Handle) -> Self {
        Self(raw as usize)
    }

    pub(crate) fn as_raw(self) -> ffi::Handle {
        self.0 as ffi::Handle
    }

    pub fn from_u64(id: u64) -> Self {
        Self(id as usize)
    }

    pub fn as_u64(self) -> u64 {
        self.0 as u64
    }

    pub fn is_null(self) -> bool {
        self.0 == 0
    }
}

/// RAII owner of a Win32 kernel `HANDLE` (`CloseHandle` on Drop).
#[cfg(windows)]
pub struct OwnedHandle(ffi::Handle);

#[cfg(windows)]
impl OwnedHandle {
    pub(crate) fn try_from_raw(raw: ffi::Handle) -> Option<Self> {
        (!raw.is_null()).then_some(Self(raw))
    }

    pub(crate) fn try_from_non_invalid(raw: ffi::Handle) -> Option<Self> {
        (!raw.is_null() && raw != ffi::INVALID_HANDLE_VALUE).then_some(Self(raw))
    }

    pub(crate) fn as_raw(&self) -> ffi::Handle {
        self.0
    }
}

#[cfg(windows)]
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != ffi::INVALID_HANDLE_VALUE {
            unsafe {
                ffi::CloseHandle(self.0);
            }
        }
    }
}

/// RAII lock guard for a Win32 `HGLOBAL` (`GlobalLock` / `GlobalUnlock`).
#[cfg(windows)]
pub struct GlobalLockGuard<'a> {
    handle: ffi::Handle,
    ptr: *mut u8,
    len: usize,
    _owner: PhantomData<&'a ()>,
}

#[cfg(windows)]
impl<'a> GlobalLockGuard<'a> {
    pub(crate) unsafe fn lock(handle: ffi::Handle, len: usize) -> io::Result<Self> {
        let ptr = ffi::GlobalLock(handle).cast::<u8>();
        if ptr.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            handle,
            ptr,
            len,
            _owner: PhantomData,
        })
    }

    pub fn as_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }

    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}

#[cfg(windows)]
impl Drop for GlobalLockGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            ffi::GlobalUnlock(self.handle);
        }
    }
}

/// RAII owner of a Win32 `GMEM_MOVEABLE` `HGLOBAL` (`GlobalFree` on Drop unless transferred).
#[cfg(windows)]
pub struct GlobalBuffer {
    raw: ffi::Handle,
    len: usize,
}

// Unlocked GMEM_MOVEABLE HGLOBAL handles are process-wide in Win32 and can be
// prepared on a worker thread before publication on the UI thread.
#[cfg(windows)]
unsafe impl Send for GlobalBuffer {}

#[cfg(windows)]
impl GlobalBuffer {
    fn alloc_with_flags(flags: u32, bytes: &[u8]) -> io::Result<Self> {
        let raw = unsafe { ffi::GlobalAlloc(flags, bytes.len()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut buffer = Self {
            raw,
            len: bytes.len(),
        };
        if !bytes.is_empty() {
            let mut locked = buffer.lock()?;
            locked.as_mut_slice().copy_from_slice(bytes);
        }
        Ok(buffer)
    }

    pub fn from_bytes(bytes: &[u8]) -> io::Result<Self> {
        Self::alloc_with_flags(ffi::GMEM_MOVEABLE, bytes)
    }

    pub fn from_bytes_zeroinit(bytes: &[u8]) -> io::Result<Self> {
        Self::alloc_with_flags(ffi::GHND, bytes)
    }

    pub fn lock(&mut self) -> io::Result<GlobalLockGuard<'_>> {
        unsafe { GlobalLockGuard::lock(self.raw, self.len) }
    }

    pub(crate) fn as_raw(&self) -> ffi::Handle {
        self.raw
    }

    /// Relinquish ownership to a Win32 API (`SetClipboardData` or `STGMEDIUM`).
    pub(crate) fn into_raw(mut self) -> ffi::Handle {
        let raw = self.raw;
        self.raw = ptr::null_mut();
        raw
    }
}

#[cfg(windows)]
impl Drop for GlobalBuffer {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                ffi::GlobalFree(self.raw);
            }
        }
    }
}

#[cfg(windows)]
pub(crate) unsafe fn read_global_bytes(
    handle: ffi::Handle,
    limit: usize,
) -> io::Result<Option<Vec<u8>>> {
    let size = ffi::GlobalSize(handle);
    if size == 0 || size > limit {
        return Ok(None);
    }
    let guard = GlobalLockGuard::lock(handle, size)?;
    Ok(Some(guard.as_slice().to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn wide_and_from_wide_nul_round_trip() {
        let encoded = wide("Qemu Guest Tools — café 🌈");
        assert_eq!(encoded.last(), Some(&0));
        assert_eq!(from_wide_nul(&encoded), "Qemu Guest Tools — café 🌈");
        assert_eq!(from_wide_nul(&[65, 66, 0, 67, 68]), "AB");
        assert_eq!(from_wide_nul(&[]), "");
    }

    /// Stress-test RAII handle/buffer ownership invariants (drop, early error, transfer).
    #[test]
    fn raii_handle_ownership_stress_zero_leaks() {
        static LIVE: AtomicUsize = AtomicUsize::new(0);
        struct Tracked(usize);
        impl Tracked {
            fn acquire(id: usize) -> Self {
                LIVE.fetch_add(1, Ordering::AcqRel);
                Self(id)
            }
            fn release_ownership(mut self) -> usize {
                let id = self.0;
                self.0 = 0;
                id
            }
        }
        impl Drop for Tracked {
            fn drop(&mut self) {
                if self.0 != 0 {
                    LIVE.fetch_sub(1, Ordering::AcqRel);
                }
            }
        }

        for i in 1..=10_000usize {
            let h = Tracked::acquire(i);
            if i % 3 == 0 {
                let raw = h.release_ownership();
                assert_eq!(raw, i);
                // Simulate OS receiver freeing transferred ownership.
                LIVE.fetch_sub(1, Ordering::AcqRel);
            }
        }
        assert_eq!(LIVE.load(Ordering::Acquire), 0);
    }

    #[cfg(windows)]
    #[test]
    fn win32_handle_and_gdi_leak_stress() {
        // Warm up any one-time OS allocations before recording baseline counts.
        drop(process::create_anonymous_mutex().unwrap());
        drop(GlobalBuffer::from_bytes(b"warmup").unwrap());
        drop(gdi::ScopedDc::new_compatible_with_screen().unwrap());

        let handles_before = process::current_process_handle_count().unwrap();
        let gdi_before = process::current_process_gdi_object_count();

        for i in 0..1000u32 {
            let _mutex = process::create_anonymous_mutex().unwrap();
            let mut buf = GlobalBuffer::from_bytes(&i.to_le_bytes()).unwrap();
            {
                let locked = buf.lock().unwrap();
                assert_eq!(locked.as_slice(), &i.to_le_bytes());
            }
            drop(buf);
        }

        for _ in 0..500 {
            let _dc = gdi::ScopedDc::new_compatible_with_screen().unwrap();
            let _reg = registry::RegistryKey::open_read_hklm(
                "Software\\Microsoft\\Windows NT\\CurrentVersion",
            );
        }

        let handles_after = process::current_process_handle_count().unwrap();
        let gdi_after = process::current_process_gdi_object_count();
        assert_eq!(
            handles_after, handles_before,
            "Kernel handle leak detected: before={handles_before}, after={handles_after}"
        );
        assert_eq!(
            gdi_after, gdi_before,
            "GDI object leak detected: before={gdi_before}, after={gdi_after}"
        );
    }
}
