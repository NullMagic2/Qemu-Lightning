// Module: qemu_lightning.opengl.reactos.dxgi_factory
// Purpose: Provide checked failure results for optional DXGI discovery on NT5/ReactOS.
// Created: 2026-12-25
// Architecture: Pure-Rust extern "system" replacement for reactos_dxgi_factory.cpp.

use crate::win_ffi::{GUID, HRESULT};
use std::ffi::c_void;

pub const E_NOINTERFACE: HRESULT = 0x8000_4002u32 as HRESULT;
pub const E_POINTER: HRESULT = 0x8000_4003u32 as HRESULT;

#[no_mangle]
pub unsafe extern "system" fn ql_reactos_missing_dxgi_factory(
    _interface_id: *const GUID,
    factory: *mut *mut c_void,
) -> HRESULT {
    if factory.is_null() {
        return E_POINTER;
    }
    *factory = std::ptr::null_mut();
    E_NOINTERFACE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_dxgi_factory_handles_null_and_clears_output() {
        assert_eq!(
            unsafe { ql_reactos_missing_dxgi_factory(std::ptr::null(), std::ptr::null_mut()) },
            E_POINTER
        );
        let mut out: *mut c_void = 0x1234usize as *mut c_void;
        assert_eq!(
            unsafe { ql_reactos_missing_dxgi_factory(std::ptr::null(), &mut out) },
            E_NOINTERFACE
        );
        assert!(out.is_null());
    }
}
