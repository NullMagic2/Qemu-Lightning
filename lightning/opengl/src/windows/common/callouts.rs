// Module: qemu_lightning.opengl.windows.callouts
// Purpose: Pure-Rust DllMain callout fixture logic replacing windows_lifecycle_callout.cpp and loader_context_callout.cpp.
// Created: 2026-12-25
// Architecture: Provides the exact loader-lock refusal bitmask and legacy WGL context-upgrade probe.

use crate::gl_acceptance::{
    bind_proc, bind_wgl_extension, FnLifecycleGetStatus, FnLifecycleRecreate, FnLifecycleShutdown,
    FnWglCreateContext, FnWglDeleteContext, FnWglGetProcAddress, FnWglMakeCurrent,
};
use crate::win_ffi::{sys, to_wide, *};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};

pub const SHUTDOWN_REFUSED: DWORD = 1;
pub const RECREATE_REFUSED: DWORD = 2;
pub const STATUS_REFUSED: DWORD = 4;

static OBSERVED_CALLOUT_MASK: AtomicU32 = AtomicU32::new(0);

#[no_mangle]
pub extern "system" fn QemuLightningOpenGLLifecycleCalloutResult() -> DWORD {
    OBSERVED_CALLOUT_MASK.load(Ordering::Acquire)
}

/// Probes a preloaded `opengl32.dll` from inside a loader callout, recording which
/// lifecycle exports refused execution with `ERROR_LOCK_VIOLATION`.
pub fn run_lifecycle_callout_probe() -> DWORD {
    let opengl_w = to_wide("opengl32.dll");
    let runtime = unsafe { sys::GetModuleHandleW(opengl_w.as_ptr()) };
    if runtime.is_null() {
        return 0;
    }
    let shutdown: Option<FnLifecycleShutdown> =
        unsafe { bind_proc(runtime, b"QemuLightningOpenGLShutdown\0") };
    let recreate: Option<FnLifecycleRecreate> =
        unsafe { bind_proc(runtime, b"QemuLightningOpenGLRecreate\0") };
    let status: Option<FnLifecycleGetStatus> =
        unsafe { bind_proc(runtime, b"QemuLightningOpenGLGetStatus\0") };

    let mut value = QemuLightningOpenGLStatus {
        size: std::mem::size_of::<QemuLightningOpenGLStatus>() as DWORD,
        abi: QL_OPENGL_RUNTIME_ABI,
        ..Default::default()
    };
    let mut mask = 0u32;
    if shutdown.is_some_and(|f| unsafe { f() } == ERROR_LOCK_VIOLATION) {
        mask |= SHUTDOWN_REFUSED;
    }
    if recreate.is_some_and(|f| unsafe { f() } == ERROR_LOCK_VIOLATION) {
        mask |= RECREATE_REFUSED;
    }
    if status.is_some_and(|f| unsafe { f(&mut value) } == ERROR_LOCK_VIOLATION) {
        mask |= STATUS_REFUSED;
    }
    OBSERVED_CALLOUT_MASK.store(mask, Ordering::Release);
    mask
}

type FnWglCreateContextAttribsArb = unsafe extern "system" fn(HDC, HGLRC, *const INT) -> HGLRC;

/// Reproduces legacy WGL context creation + `wglCreateContextAttribsARB` upgrade inside a callout.
pub fn run_loader_context_callout(module: HINSTANCE) -> bool {
    let opengl = unsafe { sys::LoadLibraryA(b"opengl32.dll\0".as_ptr()) };
    if opengl.is_null() {
        return false;
    }
    let (Some(wgl_create), Some(wgl_make_current), Some(wgl_delete), Some(wgl_get_proc)) = (
        unsafe { bind_proc::<FnWglCreateContext>(opengl, b"wglCreateContext\0") },
        unsafe { bind_proc::<FnWglMakeCurrent>(opengl, b"wglMakeCurrent\0") },
        unsafe { bind_proc::<FnWglDeleteContext>(opengl, b"wglDeleteContext\0") },
        unsafe { bind_proc::<FnWglGetProcAddress>(opengl, b"wglGetProcAddress\0") },
    ) else {
        return false;
    };

    let class_name = b"LightningLoaderContext\0";
    let wc = WNDCLASSA {
        style: CS_OWNDC,
        lpfnWndProc: Some(sys::DefWindowProcA),
        hInstance: module,
        lpszClassName: class_name.as_ptr(),
        ..Default::default()
    };
    if unsafe { sys::RegisterClassA(&wc) } == 0 {
        return false;
    }
    let window = unsafe {
        sys::CreateWindowExA(
            0,
            class_name.as_ptr(),
            class_name.as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            module,
            null_mut(),
        )
    };
    if window.is_null() {
        return false;
    }
    let dc = unsafe { sys::GetDC(window) };
    let pfd = PIXELFORMATDESCRIPTOR {
        nSize: std::mem::size_of::<PIXELFORMATDESCRIPTOR>() as WORD,
        nVersion: 1,
        dwFlags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER,
        iPixelType: PFD_TYPE_RGBA,
        cColorBits: 32,
        ..Default::default()
    };
    let selected = unsafe { sys::ChoosePixelFormat(dc, &pfd) };
    if selected == 0 || unsafe { sys::SetPixelFormat(dc, selected, &pfd) } == FALSE {
        return false;
    }
    let initial = unsafe { wgl_create(dc) };
    if initial.is_null() || unsafe { wgl_make_current(dc, initial) } == FALSE {
        return false;
    }
    let Some(create_attribs): Option<FnWglCreateContextAttribsArb> =
        (unsafe { bind_wgl_extension(wgl_get_proc, b"wglCreateContextAttribsARB\0") })
    else {
        return false;
    };
    const WGL_CONTEXT_MAJOR: INT = 0x2091;
    const WGL_CONTEXT_MINOR: INT = 0x2092;
    let attrs = [WGL_CONTEXT_MAJOR, 3, WGL_CONTEXT_MINOR, 3, 0];
    let upgraded = unsafe { create_attribs(dc, null_mut(), attrs.as_ptr()) };
    unsafe { wgl_make_current(null_mut(), null_mut()) };
    let mut success = !upgraded.is_null() && unsafe { wgl_delete(upgraded) } != FALSE;
    success = unsafe { wgl_delete(initial) } != FALSE && success;
    unsafe {
        sys::ReleaseDC(window, dc);
        sys::DestroyWindow(window);
        let class_w = to_wide("LightningLoaderContext");
        sys::UnregisterClassW(class_w.as_ptr(), module);
        sys::OutputDebugStringA(if success {
            b"LOADER_CONTEXT callout_success\n\0".as_ptr()
        } else {
            b"LOADER_CONTEXT callout_failure\n\0".as_ptr()
        });
    }
    let _ = null::<u8>();
    success
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_callout_bitmask_constants() {
        assert_eq!(SHUTDOWN_REFUSED | RECREATE_REFUSED | STATUS_REFUSED, 7);
        assert_eq!(QemuLightningOpenGLLifecycleCalloutResult(), 0);
    }
}
