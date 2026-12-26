// Module: qemu_lightning.opengl.reactos_multidraw_upload
// Purpose: WGL regression workload exercising u_vbuf client-array multi-draw & indexed uploads.
// Created: 2026-12-25
// Architecture: Pure-Rust replacement for tests/reactos-multidraw-upload.cpp.

use lightning_opengl::gl_acceptance::{
    bind_proc, bind_wgl_extension, FnGlDrawElements, FnGlEnableClientState, FnGlFinish,
    FnGlGetError, FnGlVertexPointer, FnWglCreateContext, FnWglDeleteContext, FnWglGetProcAddress,
    FnWglMakeCurrent,
};
use lightning_opengl::win_ffi::{sys, *};
use std::ffi::c_void;
use std::process::ExitCode;
use std::ptr::{null, null_mut};

type FnGlMultiDrawArrays = unsafe extern "system" fn(GLenum, *const GLint, *const GLsizei, GLsizei);

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let iterations: u32 = if let Some(first) = args.first() {
        let Some(v) = first.parse::<u32>().ok().filter(|&v| v > 0 && v <= 100_000) else {
            return ExitCode::from(2);
        };
        v
    } else {
        1024
    };

    let opengl = unsafe { sys::LoadLibraryA(b"opengl32.dll\0".as_ptr()) };
    if opengl.is_null() {
        return ExitCode::from(3);
    }
    let (Some(wgl_create), Some(wgl_make_current), Some(wgl_delete), Some(wgl_get_proc), Some(enable_cs), Some(vertex_ptr), Some(draw_elements), Some(gl_finish), Some(gl_get_error)) = (
        unsafe { bind_proc::<FnWglCreateContext>(opengl, b"wglCreateContext\0") },
        unsafe { bind_proc::<FnWglMakeCurrent>(opengl, b"wglMakeCurrent\0") },
        unsafe { bind_proc::<FnWglDeleteContext>(opengl, b"wglDeleteContext\0") },
        unsafe { bind_proc::<FnWglGetProcAddress>(opengl, b"wglGetProcAddress\0") },
        unsafe { bind_proc::<FnGlEnableClientState>(opengl, b"glEnableClientState\0") },
        unsafe { bind_proc::<FnGlVertexPointer>(opengl, b"glVertexPointer\0") },
        unsafe { bind_proc::<FnGlDrawElements>(opengl, b"glDrawElements\0") },
        unsafe { bind_proc::<FnGlFinish>(opengl, b"glFinish\0") },
        unsafe { bind_proc::<FnGlGetError>(opengl, b"glGetError\0") },
    ) else {
        return ExitCode::from(3);
    };

    let class_name = b"LightningMultiDrawUpload\0";
    let title = b"Lightning multi-draw upload\0";
    let hinst = unsafe { sys::GetModuleHandleA(null()) };
    let wc = WNDCLASSA {
        lpfnWndProc: Some(sys::DefWindowProcA),
        hInstance: hinst,
        lpszClassName: class_name.as_ptr(),
        ..Default::default()
    };
    if unsafe { sys::RegisterClassA(&wc) } == 0 {
        return ExitCode::from(3);
    }
    let window = unsafe {
        sys::CreateWindowExA(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            320,
            240,
            null_mut(),
            null_mut(),
            hinst,
            null_mut(),
        )
    };
    if window.is_null() {
        return ExitCode::from(4);
    }
    let dc = unsafe { sys::GetDC(window) };
    let pfd = PIXELFORMATDESCRIPTOR {
        nSize: std::mem::size_of::<PIXELFORMATDESCRIPTOR>() as WORD,
        nVersion: 1,
        dwFlags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER,
        iPixelType: PFD_TYPE_RGBA,
        cColorBits: 32,
        iLayerType: PFD_MAIN_PLANE,
        ..Default::default()
    };
    let fmt = unsafe { sys::ChoosePixelFormat(dc, &pfd) };
    if fmt == 0 || unsafe { sys::SetPixelFormat(dc, fmt, &pfd) } == FALSE {
        return ExitCode::from(5);
    }
    let context = unsafe { wgl_create(dc) };
    if context.is_null() || unsafe { wgl_make_current(dc, context) } == FALSE {
        return ExitCode::from(6);
    }
    let Some(multi_draw): Option<FnGlMultiDrawArrays> =
        (unsafe { bind_wgl_extension(wgl_get_proc, b"glMultiDrawArrays\0") })
    else {
        eprintln!("glMultiDrawArrays is unavailable");
        return ExitCode::from(7);
    };

    let starts: [GLint; 2] = [90_000, 100_000];
    let counts: [GLsizei; 2] = [3, 3];
    let mut vertices = vec![0.0f32; ((starts[1] + counts[1]) * 3) as usize];
    for start in starts {
        let s = start as usize;
        vertices[s * 3] = -0.5;
        vertices[(s + 1) * 3] = 0.5;
        vertices[(s + 2) * 3 + 1] = 0.5;
    }
    vertices[0] = -0.5;
    vertices[3] = 0.5;
    vertices[7] = 0.5;
    let indices: [GLushort; 3] = [0, 1, 2];

    unsafe {
        enable_cs(GL_VERTEX_ARRAY);
        vertex_ptr(3, GL_FLOAT, 0, vertices.as_ptr().cast::<c_void>());
    }
    for iteration in 0..iterations {
        unsafe {
            multi_draw(GL_TRIANGLES, starts.as_ptr(), counts.as_ptr(), starts.len() as GLsizei);
            draw_elements(
                GL_TRIANGLES,
                indices.len() as GLsizei,
                GL_UNSIGNED_SHORT,
                indices.as_ptr().cast::<c_void>(),
            );
        }
        if (iteration & 63) == 63 {
            unsafe { gl_finish() };
            let err = unsafe { gl_get_error() };
            if err != GL_NO_ERROR {
                eprintln!("GL error 0x{err:x} after {} multi-draws", iteration + 1);
                return ExitCode::from(8);
            }
            let mut mem = PROCESS_MEMORY_COUNTERS {
                cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as DWORD,
                ..Default::default()
            };
            if unsafe { sys::GetProcessMemoryInfo(sys::GetCurrentProcess(), &mut mem, mem.cb) } != FALSE {
                println!("draws={} private={} KiB", iteration + 1, mem.PagefileUsage / 1024);
            }
            let mut msg = MSG::default();
            while unsafe { sys::PeekMessageA(&mut msg, null_mut(), 0, 0, PM_REMOVE) } != FALSE {
                unsafe {
                    sys::TranslateMessage(&msg);
                    sys::DispatchMessageA(&msg);
                }
            }
        }
    }

    unsafe {
        gl_finish();
        wgl_make_current(null_mut(), null_mut());
        wgl_delete(context);
        sys::ReleaseDC(window, dc);
        sys::DestroyWindow(window);
    }
    ExitCode::SUCCESS
}
