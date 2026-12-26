// Module: qemu_lightning.opengl.buffer_lifetime_acceptance
// Purpose: Exercise 16,384 dynamic VBO updates with exact GPU pixel readback and clean teardown.
// Created: 2026-12-25
// Architecture: Pure-Rust replacement for buffer_lifetime_acceptance.cpp.

use lightning_opengl::gl_acceptance::{bind_proc, bind_wgl_extension, dispatch_messages, stage, FnGlDrawArrays, FnGlEnableClientState, FnGlVertexPointer, Scene};
use lightning_opengl::runtime::configure_runtime;
use lightning_opengl::win_ffi::{sys, *};
use std::ffi::c_void;
use std::process::ExitCode;
use std::ptr::null;

type FnGlGenBuffers = unsafe extern "system" fn(GLsizei, *mut GLuint);
type FnGlBindBuffer = unsafe extern "system" fn(GLenum, GLuint);
type FnGlBufferData = unsafe extern "system" fn(GLenum, isize, *const c_void, GLenum);
type FnGlDeleteBuffers = unsafe extern "system" fn(GLsizei, *const GLuint);

fn main() -> ExitCode {
    stage("buffer_lifetime_main");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let updates: u32 = args
        .first()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(16_384)
        .clamp(1, 65_536);

    if let Err(err) = configure_runtime() {
        eprintln!("Native Venus configuration failed: {err}");
        return ExitCode::from(1);
    }

    let mut scene = Scene::new("QemuLightningBufferLifetimeAcceptance");
    if !scene.load_packaged_opengl()
        || !scene.create_window_and_context(64, 64, false, HWND_TOP, "Lightning Buffer Lifetime")
    {
        return ExitCode::from(1);
    }
    let Some(api) = scene.api.as_ref() else {
        return ExitCode::from(1);
    };
    if !api.verify_zink_renderer() {
        return ExitCode::from(1);
    }

    let (Some(gen_buffers), Some(bind_buffer), Some(buffer_data), Some(delete_buffers), Some(enable_cs), Some(vertex_ptr), Some(draw_arrays)) = (
        unsafe { bind_wgl_extension::<FnGlGenBuffers>(api.get_proc_address, b"glGenBuffers\0") },
        unsafe { bind_wgl_extension::<FnGlBindBuffer>(api.get_proc_address, b"glBindBuffer\0") },
        unsafe { bind_wgl_extension::<FnGlBufferData>(api.get_proc_address, b"glBufferData\0") },
        unsafe { bind_wgl_extension::<FnGlDeleteBuffers>(api.get_proc_address, b"glDeleteBuffers\0") },
        unsafe { bind_proc::<FnGlEnableClientState>(scene.library, b"glEnableClientState\0") },
        unsafe { bind_proc::<FnGlVertexPointer>(scene.library, b"glVertexPointer\0") },
        unsafe { bind_proc::<FnGlDrawArrays>(scene.library, b"glDrawArrays\0") },
    ) else {
        eprintln!("Required VBO/draw entry points unavailable.");
        return ExitCode::from(1);
    };

    let mut buffer: GLuint = 0;
    unsafe {
        gen_buffers(1, &mut buffer);
        bind_buffer(GL_ARRAY_BUFFER, buffer);
        enable_cs(GL_VERTEX_ARRAY);
        (api.gl_viewport)(0, 0, 64, 64);
        (api.gl_disable)(GL_DITHER);
        (api.gl_clear_color)(0.0, 0.0, 0.0, 1.0);
    }
    if buffer == 0 {
        return ExitCode::from(1);
    }

    let triangle: [f32; 9] = [-1.0, -1.0, 0.0, 1.0, -1.0, 0.0, 0.0, 1.0, 0.0];
    let deadline_ms: DWORD = 120_000;
    let start = unsafe { sys::GetTickCount() };
    let mut passed = true;

    for step in 0..updates {
        if unsafe { sys::GetTickCount() }.wrapping_sub(start) >= deadline_ms || !dispatch_messages() {
            eprintln!("Buffer streaming timed out at step {step}");
            passed = false;
            break;
        }
        let red: u8 = if step % 2 == 0 { 255 } else { 0 };
        let blue: u8 = if step % 2 == 0 { 0 } else { 255 };
        unsafe {
            buffer_data(
                GL_ARRAY_BUFFER,
                std::mem::size_of_val(&triangle) as isize,
                triangle.as_ptr().cast::<c_void>(),
                GL_DYNAMIC_DRAW,
            );
            vertex_ptr(3, GL_FLOAT, 0, null());
            (api.gl_clear)(GL_COLOR_BUFFER_BIT);
            (api.gl_color3f)(red as f32 / 255.0, 0.0, blue as f32 / 255.0);
            draw_arrays(GL_TRIANGLES, 0, 3);
        }
        if (step & 255) == 255 || step + 1 == updates {
            unsafe {
                (api.gl_finish)();
                (api.gl_read_buffer)(GL_BACK);
            }
            if !api.expected_pixel(32, 16, red, 0, blue) || unsafe { (api.gl_get_error)() } != GL_NO_ERROR {
                eprintln!("Buffer lifetime pixel/GL error at step {step}");
                passed = false;
                break;
            }
        }
    }

    unsafe {
        bind_buffer(GL_ARRAY_BUFFER, 0);
        delete_buffers(1, &buffer);
    }
    passed = scene.close() && passed;
    println!(
        "BUFFER_LIFETIME_UPDATES={updates} RESULT={}",
        if passed { "PASS" } else { "FAIL" }
    );
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
