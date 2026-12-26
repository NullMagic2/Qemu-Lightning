// Module: qemu_lightning.opengl.windows.common.icd_runtime
// Purpose: Pure-Rust module-relative Windows Vulkan loader selection replacing windows_icd_runtime.cpp.
// Created: 2026-12-25
// Architecture: Reuses runtime::configure_manifest_environment; exports exact C ABI for Mesa WGL/Zink.

use crate::runtime::{configure_manifest_environment, validate_trusted_basename, wide_slice_to_string};
use crate::win_ffi::{sys, *};
use std::ffi::c_void;
use std::ptr::null_mut;

const DRIVER_VERSION: u32 = 1;
const ERROR_REVISION_MISMATCH: DWORD = 1306;
const GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT: DWORD = 0x0000_0002;
const GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: DWORD = 0x0000_0004;
const LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR: DWORD = 0x0000_0100;
const LOAD_LIBRARY_SEARCH_SYSTEM32: DWORD = 0x0000_0800;

static MODULE_ANCHOR: u8 = 0;

pub fn module_sibling_path_from_anchor(anchor: *const u8, basename: &str) -> Result<Vec<u16>, DWORD> {
    validate_trusted_basename(basename)?;
    let mut owner: HMODULE = null_mut();
    // SAFETY: Resolving our own module handle via immutable static anchor without bumping refcount.
    let ok = unsafe {
        sys::GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            anchor.cast::<u16>(),
            &mut owner,
        )
    };
    if ok == FALSE {
        return Err(unsafe { sys::GetLastError() });
    }
    let mut buf = vec![0u16; 32_768];
    let len = unsafe { sys::GetModuleFileNameW(owner, buf.as_mut_ptr(), buf.len() as DWORD) } as usize;
    if len == 0 {
        return Err(unsafe { sys::GetLastError() });
    }
    if len >= buf.len() {
        return Err(ERROR_FILENAME_EXCED_RANGE);
    }
    let Some(slash) = buf[..len].iter().rposition(|&c| c == b'\\' as u16 || c == b'/' as u16) else {
        return Err(ERROR_BAD_PATHNAME);
    };
    let suffix: Vec<u16> = basename.encode_utf16().collect();
    if slash + 1 + suffix.len() >= buf.len() {
        return Err(ERROR_FILENAME_EXCED_RANGE);
    }
    let mut out = Vec::with_capacity(slash + 1 + suffix.len() + 1);
    out.extend_from_slice(&buf[..=slash]);
    out.extend_from_slice(&suffix);
    out.push(0);
    Ok(out)
}

fn initialize_runtime() -> Result<(), DWORD> {
    let manifest = module_sibling_path_from_anchor(&MODULE_ANCHOR, "QemuLightningVulkan.json")?;
    configure_manifest_environment(&manifest)
}

#[no_mangle]
pub unsafe extern "system" fn ql_windows_icd_validate_version(version: u32) -> i32 {
    let result = if version == DRIVER_VERSION {
        initialize_runtime()
    } else {
        Err(ERROR_REVISION_MISMATCH)
    };
    match result {
        Ok(()) => TRUE,
        Err(err) => {
            sys::SetLastError(err);
            FALSE
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn ql_windows_open_vulkan_loader() -> *mut c_void {
    if let Err(err) = initialize_runtime() {
        sys::SetLastError(err);
        return null_mut();
    }
    let expected = match module_sibling_path_from_anchor(&MODULE_ANCHOR, "QemuLightningVulkanLoader.dll") {
        Ok(p) => p,
        Err(err) => {
            sys::SetLastError(err);
            return null_mut();
        }
    };
    let module = sys::LoadLibraryExW(
        expected.as_ptr(),
        null_mut(),
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
    );
    if module.is_null() {
        return null_mut();
    }
    let mut actual = vec![0u16; 32_768];
    let len = sys::GetModuleFileNameW(module, actual.as_mut_ptr(), actual.len() as DWORD) as usize;
    if len == 0
        || len >= actual.len()
        || !wide_slice_to_string(&actual[..len]).eq_ignore_ascii_case(&wide_slice_to_string(&expected))
    {
        sys::FreeLibrary(module);
        sys::SetLastError(ERROR_INVALID_DLL);
        return null_mut();
    }
    module
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_mismatch_is_rejected() {
        assert_eq!(unsafe { ql_windows_icd_validate_version(2) }, FALSE);
    }
}
