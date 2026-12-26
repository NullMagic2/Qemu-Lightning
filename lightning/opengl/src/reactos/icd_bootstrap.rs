// Module: qemu_lightning.opengl.reactos.icd_bootstrap
// Purpose: Pure-Rust NT5 installed ICD bootstrap replacing reactos_icd_bootstrap.cpp.
// Created: 2026-12-25
// Architecture: Reuses windows::common::icd_runtime::module_sibling_path_from_anchor and runtime::configure_manifest_environment.

use crate::runtime::configure_manifest_environment;
use crate::win_ffi::{sys, to_wide, *};
use crate::windows::common::icd_runtime::module_sibling_path_from_anchor;
use std::ffi::c_void;
use std::ptr::null_mut;

const NT5_DRIVER_VERSION: u32 = 1;
const ERROR_REVISION_MISMATCH: DWORD = 1306;

static NT5_MODULE_ANCHOR: u8 = 0;

fn initialize_nt5_runtime() -> Result<(), DWORD> {
    let manifest = module_sibling_path_from_anchor(&NT5_MODULE_ANCHOR, "QemuLightningVulkan.json")?;
    configure_manifest_environment(&manifest)
}

#[no_mangle]
pub unsafe extern "C" fn ql_nt5_context_may_thread() -> i32 {
    type FnInLoaderCallout = unsafe extern "system" fn() -> BOOLEAN;
    let ntdll_w = to_wide("ntdll.dll");
    let ntdll = sys::GetModuleHandleW(ntdll_w.as_ptr());
    let addr = if !ntdll.is_null() {
        sys::GetProcAddress(ntdll, b"RtlIsThreadWithinLoaderCallout\0".as_ptr())
    } else {
        std::ptr::null()
    };
    if addr.is_null() {
        sys::OutputDebugStringA(b"Lightning NT5 WGL: loader callout selects synchronous context.\n\0".as_ptr());
        return FALSE;
    }
    let in_callout: FnInLoaderCallout = std::mem::transmute(addr);
    if in_callout() != 0 {
        sys::OutputDebugStringA(b"Lightning NT5 WGL: loader callout selects synchronous context.\n\0".as_ptr());
        return FALSE;
    }
    TRUE
}

#[no_mangle]
pub unsafe extern "system" fn ql_nt5_icd_validate_version(version: u32) -> i32 {
    if version != NT5_DRIVER_VERSION {
        sys::SetLastError(ERROR_REVISION_MISMATCH);
        return FALSE;
    }
    match initialize_nt5_runtime() {
        Ok(()) => TRUE,
        Err(err) => {
            sys::SetLastError(err);
            FALSE
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn ql_nt5_open_vulkan_loader() -> *mut c_void {
    if let Err(err) = initialize_nt5_runtime() {
        sys::SetLastError(err);
        return null_mut();
    }
    let path = match module_sibling_path_from_anchor(&NT5_MODULE_ANCHOR, "QemuLightningVulkanLoader.dll") {
        Ok(p) => p,
        Err(err) => {
            sys::SetLastError(err);
            return null_mut();
        }
    };
    sys::LoadLibraryW(path.as_ptr())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nt5_icd_rejects_wrong_version() {
        assert_eq!(unsafe { ql_nt5_icd_validate_version(0) }, FALSE);
    }
}
