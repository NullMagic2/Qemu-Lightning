// Module: qemu_lightning.opengl.windows_gpu_present_acceptance
// Purpose: Verify Windows GPU-resident WGL presentation across resize, hide/show, and context lifecycle.
// Created: 2026-12-25
// Architecture: Pure-Rust replacement for windows_gpu_present_acceptance.cpp.

use lightning_opengl::gl_acceptance::{dispatch_messages, stage, Scene};
use lightning_opengl::runtime::{configure_runtime, require_interactive_window_station};
use lightning_opengl::win_ffi::{sys, *};
use std::process::ExitCode;

fn resize_window(window: HWND, width: i32, height: i32) -> bool {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    let style = WS_POPUP;
    unsafe {
        if sys::AdjustWindowRect(&mut rect, style, FALSE) == FALSE {
            return false;
        }
        sys::SetWindowPos(
            window,
            HWND_TOPMOST,
            80,
            80,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_SHOWWINDOW | SWP_NOACTIVATE,
        ) != FALSE
            && dispatch_messages()
    }
}

fn run_lifecycle() -> bool {
    let mut scene = Scene::new("QemuLightningOpenGLGpuPresentAcceptance");
    if !scene.load_packaged_opengl()
        || !scene.create_window_and_context(64, 64, true, HWND_TOPMOST, "Lightning GPU Present Acceptance")
    {
        return false;
    }

    let sizes = [(64, 64), (320, 240), (641, 359), (64, 64)];
    let mut frame = 0u32;
    for cycle in 0..2u32 {
        for &(w, h) in &sizes {
            if !resize_window(scene.window, w, h) {
                return false;
            }
            for _ in 0..4 {
                if !scene.render_display_list_frame(w, h, true, frame) {
                    return false;
                }
                frame += 1;
            }
            if cycle == 0 && w == 320 {
                unsafe {
                    sys::ShowWindow(scene.window, SW_HIDE);
                    dispatch_messages();
                    sys::ShowWindow(scene.window, SW_SHOWNOACTIVATE);
                    sys::SetWindowPos(
                        scene.window,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOACTIVATE,
                    );
                }
            }
        }
        if cycle == 0 {
            if !scene.close_context_and_window()
                || !scene.create_window_and_context(64, 64, true, HWND_TOPMOST, "Lightning GPU Present Acceptance")
            {
                return false;
            }
        }
    }
    println!("GPU_PRESENT_LIFECYCLE_FRAMES={frame}");
    scene.close()
}

fn run_full_hd(frames: u32, vsync: i32) -> bool {
    let mut scene = Scene::new("QemuLightningOpenGLGpuPresentAcceptance1080p");
    if !scene.load_packaged_opengl()
        || !scene.create_window_and_context(1920, 1080, true, HWND_TOPMOST, "Lightning GPU Present 1080p")
    {
        return false;
    }
    if !scene.api.as_ref().is_some_and(|a| a.configure_vsync(vsync)) {
        return false;
    }
    for frame in 0..frames {
        if !dispatch_messages()
            || unsafe { sys::IsWindow(scene.window) } == FALSE
            || !scene.render_display_list_frame(1920, 1080, true, frame)
        {
            return false;
        }
    }
    scene.close()
}

fn main() -> ExitCode {
    stage("gpu_present_main");
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(err) = require_interactive_window_station() {
        eprintln!("Interactive window station required: error {err}");
        return ExitCode::from(1);
    }
    if let Err(err) = configure_runtime() {
        eprintln!("Native Venus configuration failed: {err}");
        return ExitCode::from(1);
    }

    let passed = match args.as_slice() {
        [flag] if flag == "--lifecycle" => run_lifecycle(),
        _ => {
            let mut frames = 16u32;
            let mut vsync = 1i32;
            let mut i = 0;
            while i < args.len() {
                match args[i].as_str() {
                    "--1080p" => {}
                    "--frames" => {
                        i += 1;
                        let Some(v) = args.get(i).and_then(|s| s.parse::<u32>().ok()) else {
                            return ExitCode::from(2);
                        };
                        frames = v.clamp(1, 120);
                    }
                    "--vsync" => {
                        i += 1;
                        let Some(v) = args.get(i).and_then(|s| s.parse::<i32>().ok()) else {
                            return ExitCode::from(2);
                        };
                        vsync = v;
                    }
                    _ => {
                        eprintln!("Usage: QemuLightningOpenGLGpuPresentAcceptance [--lifecycle | --1080p --frames N --vsync 0|1]");
                        return ExitCode::from(2);
                    }
                }
                i += 1;
            }
            run_full_hd(frames, vsync)
        }
    };

    println!(
        "{}",
        if passed {
            "LIGHTNING_GPU_PRESENT_PASS"
        } else {
            "LIGHTNING_GPU_PRESENT_FAIL"
        }
    );
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
