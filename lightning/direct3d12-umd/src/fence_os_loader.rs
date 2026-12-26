//! Module: lightning.direct3d12_umd.fence_os_loader
//! Purpose: Load the official Windows monitored-fence service entry points.
//! Created: 2026-12-25 (ported from `fence_os_loader.c`)
//! Architecture: Thin secure System32 `gdi32.dll` loader boundary for `fence_os.c`.

#[cfg(windows)]
mod win {
    use core::ffi::c_void;

    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
    const GDI32_DLL_W: [u16; 10] = [
        b'g' as u16,
        b'd' as u16,
        b'i' as u16,
        b'3' as u16,
        b'2' as u16,
        b'.' as u16,
        b'd' as u16,
        b'l' as u16,
        b'l' as u16,
        0,
    ];

    unsafe extern "system" {
        fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
        fn FreeLibrary(module: *mut c_void) -> i32;
    }

    pub fn load() -> usize {
        unsafe {
            LoadLibraryExW(
                GDI32_DLL_W.as_ptr(),
                core::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            ) as usize
        }
    }

    pub unsafe fn proc(module: usize, name: *const u8) -> usize {
        unsafe { GetProcAddress(module as *mut c_void, name) as usize }
    }

    pub fn unload(module: usize) {
        unsafe {
            FreeLibrary(module as *mut c_void);
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_fence_os_load() -> usize {
    #[cfg(windows)]
    {
        win::load()
    }
    #[cfg(not(windows))]
    {
        0
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_fence_os_proc(module: usize, name: *const u8) -> usize {
    #[cfg(windows)]
    {
        unsafe { win::proc(module, name) }
    }
    #[cfg(not(windows))]
    {
        let _ = (module, name);
        0
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_fence_os_unload(module: usize) {
    #[cfg(windows)]
    {
        win::unload(module);
    }
    #[cfg(not(windows))]
    {
        let _ = module;
    }
}
