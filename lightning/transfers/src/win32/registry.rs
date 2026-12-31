//! Module: lightning.transfers.win32.registry
//! Purpose: Safe RAII wrapper over Win32 Registry keys (`HKEY`).
//! Created: 2026-12-24
//! Architecture: Guarantees RegCloseKey on Drop; bounds value reads to 32 KiB.

#![allow(dead_code)]

use super::{ffi, wide};
use std::{io, ptr};

const KEY_READ: u32 = 0x20019;
const KEY_READ_WRITE: u32 = 0x2001f;
const REG_SZ: u32 = 1;
const REG_DWORD: u32 = 4;
const MAX_REGISTRY_BYTES: usize = 32768;

fn check_status(code: i32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code))
    }
}

/// RAII Win32 registry key handle (`RegCloseKey` on Drop).
pub struct RegistryKey(ffi::Handle);

impl Drop for RegistryKey {
    fn drop(&mut self) {
        unsafe {
            ffi::RegCloseKey(self.0);
        }
    }
}

impl RegistryKey {
    pub fn open_read_hklm(path: &str) -> Option<Self> {
        let mut key = ptr::null_mut();
        let path_w = wide(path);
        let code = unsafe {
            ffi::RegOpenKeyExW(
                ffi::HKEY_LOCAL_MACHINE,
                path_w.as_ptr(),
                0,
                KEY_READ,
                &mut key,
            )
        };
        if code == 0 && !key.is_null() {
            Some(Self(key))
        } else {
            None
        }
    }

    pub fn open_write_hklm(path: &str) -> Option<Self> {
        let mut key = ptr::null_mut();
        let path_w = wide(path);
        let code = unsafe {
            ffi::RegOpenKeyExW(
                ffi::HKEY_LOCAL_MACHINE,
                path_w.as_ptr(),
                0,
                KEY_READ_WRITE,
                &mut key,
            )
        };
        if code == 0 && !key.is_null() {
            Some(Self(key))
        } else {
            None
        }
    }

    pub fn has_subkey_prefix_hklm(path: &str, prefix_ascii_lower: &str) -> bool {
        let Some(key) = Self::open_read_hklm(path) else {
            return false;
        };
        let mut buf = [0u16; 256];
        for index in 0..512u32 {
            let mut len = buf.len() as u32;
            let code = unsafe {
                ffi::RegEnumKeyExW(
                    key.0,
                    index,
                    buf.as_mut_ptr(),
                    &mut len,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            };
            if code != 0 {
                break;
            }
            let name = String::from_utf16_lossy(&buf[..len as usize]);
            if name.to_ascii_lowercase().starts_with(prefix_ascii_lower) {
                return true;
            }
        }
        false
    }

    pub fn open_or_create_hkcu(path: &str) -> io::Result<Self> {
        let mut key = ptr::null_mut();
        let path_w = wide(path);
        unsafe {
            check_status(ffi::RegCreateKeyExW(
                ffi::HKEY_CURRENT_USER,
                path_w.as_ptr(),
                0,
                ptr::null_mut(),
                0,
                KEY_READ_WRITE,
                ptr::null_mut(),
                &mut key,
                ptr::null_mut(),
            ))?;
        }
        if key.is_null() {
            return Err(io::Error::other("Registry key creation returned null"));
        }
        Ok(Self(key))
    }

    pub fn read_raw(&self, name: &str) -> io::Result<Option<(u32, Vec<u8>)>> {
        let mut kind = 0;
        let mut size = MAX_REGISTRY_BYTES as u32;
        let mut bytes = vec![0u8; MAX_REGISTRY_BYTES];
        let name_w = wide(name);
        let code = unsafe {
            ffi::RegQueryValueExW(
                self.0,
                name_w.as_ptr(),
                ptr::null_mut(),
                &mut kind,
                bytes.as_mut_ptr(),
                &mut size,
            )
        };
        if code == ffi::ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check_status(code)?;
        bytes.truncate(size as usize);
        Ok(Some((kind, bytes)))
    }

    pub fn read_string(&self, name: &str) -> Option<String> {
        let (kind, bytes) = self.read_raw(name).ok()??;
        if kind != REG_SZ || bytes.len() < 2 {
            return None;
        }
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0)
            .collect();
        String::from_utf16(&units).ok()
    }

    pub fn restore(&self, name: &str, value: &Option<(u32, Vec<u8>)>) -> io::Result<()> {
        let name_w = wide(name);
        let code = unsafe {
            match value {
                Some((kind, bytes)) => ffi::RegSetValueExW(
                    self.0,
                    name_w.as_ptr(),
                    0,
                    *kind,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                ),
                None => ffi::RegDeleteValueW(self.0, name_w.as_ptr()),
            }
        };
        if code == ffi::ERROR_FILE_NOT_FOUND && value.is_none() {
            Ok(())
        } else {
            check_status(code)
        }
    }

    pub fn set_string(&self, name: &str, value: &str) -> io::Result<()> {
        let bytes = wide(value).into_iter().flat_map(u16::to_le_bytes).collect();
        self.restore(name, &Some((REG_SZ, bytes)))
    }

    pub fn read_dword(&self, name: &str) -> Option<u32> {
        let (kind, bytes) = self.read_raw(name).ok()??;
        if kind != REG_DWORD || bytes.len() != 4 {
            return None;
        }
        Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    pub fn set_dword(&self, name: &str, value: u32) -> io::Result<()> {
        self.restore(name, &Some((REG_DWORD, value.to_le_bytes().to_vec())))
    }
}
