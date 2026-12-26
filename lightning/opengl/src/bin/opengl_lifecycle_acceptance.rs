// Module: qemu_lightning.opengl.windows_lifecycle_acceptance
// Purpose: Verify explicit WGL lifecycle ABI (GetStatus, Shutdown, Recreate, loader-callout refusal, clean unload).
// Created: 2026-12-25
// Architecture: Pure-Rust replacement for windows_lifecycle_acceptance.cpp.

use lightning_opengl::gl_acceptance::{bind_proc, stage, Scene};
use lightning_opengl::runtime::{configure_runtime, sibling_file};
use lightning_opengl::win_ffi::{sys, to_wide, *};
use std::process::ExitCode;
use std::ptr::null_mut;

type FnCalloutResult = unsafe extern "system" fn() -> DWORD;

fn main() -> ExitCode {
    stage("lifecycle_main");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let present = !args.iter().any(|a| a == "--offscreen");
    let cycles: u32 = args
        .windows(2)
        .find(|w| w[0] == "--cycles")
        .and_then(|w| w[1].parse().ok())
        .unwrap_or(4)
        .clamp(1, 20);

    if let Err(err) = configure_runtime() {
        eprintln!("Native Venus configuration failed: {err}");
        return ExitCode::from(1);
    }

    let mut scene = Scene::new("QemuLightningOpenGLLifecycleAcceptance");
    if !scene.load_packaged_opengl() {
        eprintln!("Failed to load packaged opengl32.dll");
        return ExitCode::from(1);
    }
    let Some(api) = scene.api.as_ref() else {
        return ExitCode::from(1);
    };
    let (Some(get_status), Some(shutdown), Some(recreate)) = (api.status, api.shutdown, api.recreate) else {
        eprintln!("Runtime does not export explicit lifecycle ABI.");
        return ExitCode::from(1);
    };

    // 1. Invalid ABI struct rejection check.
    let mut invalid = QemuLightningOpenGLStatus::default();
    if unsafe { get_status(&mut invalid) } == ERROR_SUCCESS {
        eprintln!("Expected invalid status struct to be rejected.");
        return ExitCode::from(1);
    }

    // 2. Verify loader-callout DLL sees ERROR_LOCK_VIOLATION for all 3 exports.
    if let Ok(callout_path) = sibling_file("QemuLightningOpenGLLifecycleCallout.dll") {
        let callout = unsafe { sys::LoadLibraryExW(callout_path.as_ptr(), null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
        if callout.is_null() {
            eprintln!("Failed to load QemuLightningOpenGLLifecycleCallout.dll");
            return ExitCode::from(1);
        }
        let observed = unsafe {
            bind_proc::<FnCalloutResult>(callout, b"QemuLightningOpenGLLifecycleCalloutResult\0")
                .map(|f| f())
                .unwrap_or(0)
        };
        unsafe { sys::FreeLibrary(callout) };
        println!("LIFECYCLE_CALLOUT_MASK=0x{observed:x}");
        if observed != 7 {
            eprintln!("Loader callout did not refuse all lifecycle calls: mask=0x{observed:x}");
            return ExitCode::from(1);
        }
    }

    // 3. Repeated create -> render -> live-context refusal -> close -> shutdown -> recreate cycles.
    for cycle in 0..cycles {
        if !scene.create_window_and_context(
            64,
            64,
            present,
            HWND_TOPMOST,
            "Lightning OpenGL Lifecycle",
        ) {
            eprintln!("Failed to create context in cycle {cycle}");
            return ExitCode::from(1);
        }
        if !scene.render_display_list_frame(64, 64, present, cycle) {
            eprintln!("Render failed in cycle {cycle}");
            return ExitCode::from(1);
        }
        // Live context must refuse Shutdown and Recreate.
        let before = scene.api.as_ref().and_then(|a| a.query_status());
        let Some(before) = before else {
            return ExitCode::from(1);
        };
        if (before.flags & (QL_OPENGL_RUNTIME_INITIALIZED | QL_OPENGL_RUNTIME_SCREEN | QL_OPENGL_RUNTIME_CONTEXTS))
            != (QL_OPENGL_RUNTIME_INITIALIZED | QL_OPENGL_RUNTIME_SCREEN | QL_OPENGL_RUNTIME_CONTEXTS)
        {
            eprintln!("Unexpected live status flags: 0x{:x}", before.flags);
            return ExitCode::from(1);
        }
        if unsafe { shutdown() } == ERROR_SUCCESS || unsafe { recreate() } == ERROR_SUCCESS {
            eprintln!("Lifecycle control must refuse calls while contexts are active.");
            return ExitCode::from(1);
        }
        if !scene.close_context_and_window() {
            return ExitCode::from(1);
        }
        if unsafe { shutdown() } != ERROR_SUCCESS {
            eprintln!("Explicit shutdown failed in cycle {cycle}");
            return ExitCode::from(1);
        }
        let Some(stopped) = scene.api.as_ref().and_then(|a| a.query_status()) else {
            return ExitCode::from(1);
        };
        if (stopped.flags & (QL_OPENGL_RUNTIME_SCREEN | QL_OPENGL_RUNTIME_CONTEXTS)) != 0 {
            eprintln!("Screen/contexts flags remained set after shutdown: 0x{:x}", stopped.flags);
            return ExitCode::from(1);
        }
        if cycle + 1 < cycles {
            if unsafe { recreate() } != ERROR_SUCCESS {
                eprintln!("Explicit recreate failed in cycle {cycle}");
                return ExitCode::from(1);
            }
            let Some(recreated) = scene.api.as_ref().and_then(|a| a.query_status()) else {
                return ExitCode::from(1);
            };
            if recreated.generation <= before.generation
                || (recreated.flags & QL_OPENGL_RUNTIME_SCREEN) != 0
            {
                eprintln!("Recreate status contract violated: gen={} flags=0x{:x}", recreated.generation, recreated.flags);
                return ExitCode::from(1);
            }
        }
    }

    // 4. Final unload must drop QemuLightningOpenGL.dll from the process address space.
    if !scene.close() {
        return ExitCode::from(1);
    }
    let icd_name = to_wide("QemuLightningOpenGL.dll");
    if !unsafe { sys::GetModuleHandleW(icd_name.as_ptr()) }.is_null() {
        eprintln!("QemuLightningOpenGL.dll remained loaded after explicit unload.");
        return ExitCode::from(1);
    }
    println!("LIGHTNING_OPENGL_LIFECYCLE_PASS cycles={cycles}");
    ExitCode::SUCCESS
}
