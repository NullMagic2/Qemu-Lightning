// Module: qemu_lightning.opengl.zero_window_acceptance
// Purpose: Verify WGL offscreen attachments survive zero-area client transitions and restore visible pixels.
// Created: 2026-12-25
// Architecture: Pure-Rust replacement for zero_window_acceptance.cpp.

use lightning_opengl::gl_acceptance::{dispatch_messages, observe_published_window_pixels, stage, Scene};
use lightning_opengl::runtime::{configure_runtime, require_interactive_window_station};
use lightning_opengl::win_ffi::{sys, *};
use std::process::ExitCode;

fn clear_and_check(scene: &Scene, w: i32, h: i32, red: u8, green: u8, blue: u8, check_window: bool) -> bool {
    let Some(api) = scene.api.as_ref() else {
        return false;
    };
    unsafe {
        (api.gl_viewport)(0, 0, w.max(1), h.max(1));
        (api.gl_clear_color)(red as f32 / 255.0, green as f32 / 255.0, blue as f32 / 255.0, 1.0);
        (api.gl_clear)(GL_COLOR_BUFFER_BIT);
        (api.gl_finish)();
        (api.gl_read_buffer)(GL_BACK);
    }
    let readback = api.expected_pixel(0, 0, red, green, blue);
    let gl_err = unsafe { (api.gl_get_error)() };
    let swapped = unsafe { (api.swap)(scene.dc) } != FALSE;
    let visible = if check_window && w > 0 && h > 0 {
        observe_published_window_pixels(scene.window, w, h, red, green, blue)
    } else {
        true
    };
    readback && gl_err == GL_NO_ERROR && swapped && visible
}

fn main() -> ExitCode {
    stage("zero_window_main");
    if let Err(err) = require_interactive_window_station() {
        eprintln!("Interactive window station required: error {err}");
        return ExitCode::from(1);
    }
    if let Err(err) = configure_runtime() {
        eprintln!("Native Venus configuration failed: {err}");
        return ExitCode::from(1);
    }

    let mut scene = Scene::new("QemuLightningZeroWindowAcceptance");
    if !scene.load_packaged_opengl()
        || !scene.create_window_and_context(64, 64, true, HWND_TOPMOST, "Lightning Zero Window")
    {
        return ExitCode::from(1);
    }

    let transitions: [(i32, i32, u8, u8, u8, bool); 6] = [
        (64, 64, 255, 0, 0, true),
        (0, 0, 0, 255, 0, false),
        (0, 64, 0, 0, 255, false),
        (64, 0, 255, 0, 255, false),
        (0, 0, 0, 255, 255, false),
        (64, 64, 255, 0, 0, true),
    ];

    let mut passed = true;
    for (idx, &(w, h, r, g, b, check_win)) in transitions.iter().enumerate() {
        unsafe {
            sys::SetWindowPos(
                scene.window,
                HWND_TOPMOST,
                80,
                80,
                w,
                h,
                SWP_SHOWWINDOW | SWP_NOACTIVATE,
            );
        }
        if !dispatch_messages() || !clear_and_check(&scene, w, h, r, g, b, check_win) {
            eprintln!("Zero-window transition {idx} ({w}x{h}) failed.");
            passed = false;
            break;
        }
    }

    passed = scene.close() && passed;
    println!(
        "{}",
        if passed {
            "LIGHTNING_ZERO_WINDOW_PASS"
        } else {
            "LIGHTNING_ZERO_WINDOW_FAIL"
        }
    );
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
