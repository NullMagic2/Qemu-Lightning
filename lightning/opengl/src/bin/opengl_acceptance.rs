// Module: qemu_lightning.opengl.acceptance
// Purpose: Require real Zink WGL fixed-function draws, depth, display lists, and desktop pixels.
// Created: 2026-12-25
// Architecture: Pure-Rust replacement for acceptance.cpp using shared gl_acceptance helpers.

use lightning_opengl::gl_acceptance::{dispatch_messages, stage, Scene};
use lightning_opengl::runtime::{
    configure_runtime, require_interactive_window_station, MAXIMUM_COMMAND_LINE,
};
use lightning_opengl::win_ffi::{sys, FALSE, HWND_TOP};
use std::process::ExitCode;

struct RunOptions {
    width: i32,
    height: i32,
    frames: u32,
    vsync: i32,
    present: bool,
    report_path: Option<String>,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            width: 64,
            height: 64,
            frames: 1,
            vsync: -1,
            present: true,
            report_path: None,
        }
    }
}

fn parse_options(args: &[String]) -> Option<RunOptions> {
    let mut opt = RunOptions::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--1080p" => {
                opt.width = 1920;
                opt.height = 1080;
            }
            "--offscreen" => opt.present = false,
            "--frames" => {
                i += 1;
                let v: u32 = args.get(i)?.parse().ok()?;
                if v == 0 || v > 120 {
                    return None;
                }
                opt.frames = v;
            }
            "--log" => {
                i += 1;
                let p = args.get(i)?;
                if opt.report_path.is_some() || p.is_empty() || p.len() >= MAXIMUM_COMMAND_LINE {
                    return None;
                }
                opt.report_path = Some(p.clone());
            }
            "--vsync" => {
                i += 1;
                match args.get(i)?.as_str() {
                    "0" => opt.vsync = 0,
                    "1" => opt.vsync = 1,
                    _ => return None,
                }
            }
            _ => return None,
        }
        i += 1;
    }
    Some(opt)
}

fn main() -> ExitCode {
    stage("main");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(options) = parse_options(&args) else {
        eprintln!("Usage: QemuLightningOpenGLAcceptance [--1080p] [--frames 1..120] [--vsync 0|1] [--offscreen] [--log FILE]");
        return ExitCode::from(2);
    };
    if let Some(ref path) = options.report_path {
        if std::fs::File::create(path).is_err() {
            eprintln!("Cannot open the explicitly requested OpenGL report.");
            return ExitCode::from(1);
        }
        stage("owned_report_opened");
    }
    println!(
        "OPENGL_TEST_MODE={}",
        if options.present {
            "WINDOWED_PRESENTATION"
        } else {
            "OFFSCREEN_NO_PRESENTATION"
        }
    );
    if options.present {
        if let Err(err) = require_interactive_window_station() {
            eprintln!("OpenGL window presentation requires an interactive window station; error {err}. Use the signed-in desktop session. --offscreen tests readback only.");
            return ExitCode::from(1);
        }
    }
    stage("configure_runtime_begin");
    let configured = configure_runtime();
    stage("configure_runtime_returned");
    if let Err(err) = configured {
        eprintln!("Native Venus configuration failed: {err}");
        return ExitCode::from(1);
    }

    let mut scene = Scene::new("QemuLightningOpenGLAcceptance");
    if !scene.load_packaged_opengl()
        || !scene.create_window_and_context(
            options.width,
            options.height,
            options.present,
            HWND_TOP,
            "Lightning OpenGL acceptance",
        )
    {
        eprintln!("Real WGL context creation failed: {}", unsafe { sys::GetLastError() });
        return ExitCode::from(1);
    }

    let mut rendered = scene
        .api
        .as_ref()
        .is_some_and(|api| api.configure_vsync(options.vsync));
    let mut freq = 0i64;
    let mut begin = 0i64;
    let mut end = 0i64;
    let clock_ready = unsafe {
        sys::QueryPerformanceFrequency(&mut freq) != FALSE
            && freq > 0
            && sys::QueryPerformanceCounter(&mut begin) != FALSE
    };
    rendered = rendered && clock_ready;
    let mut completed = 0u32;
    for frame in 0..options.frames {
        if !rendered {
            break;
        }
        println!("OPENGL_FRAME={}/{}", frame + 1, options.frames);
        rendered = dispatch_messages()
            && unsafe { sys::IsWindow(scene.window) } != FALSE
            && scene.render_display_list_frame(options.width, options.height, options.present, frame);
        if rendered {
            completed += 1;
        }
    }
    let clock_stopped = clock_ready
        && unsafe { sys::QueryPerformanceCounter(&mut end) } != FALSE
        && end >= begin;
    rendered = rendered && clock_stopped && completed == options.frames;
    println!("OPENGL_FRAMES_COMPLETED={completed}");
    if clock_stopped {
        let seconds = (end - begin) as f64 / freq as f64;
        println!("OPENGL_FRAME_INTERVAL_SECONDS={seconds:.6}");
    }
    let closed = scene.close();
    let passed = rendered && closed;
    if options.present {
        println!("{}", if passed { "LIGHTNING_OPENGL_PASS" } else { "LIGHTNING_OPENGL_FAIL" });
    } else {
        println!(
            "{}",
            if passed {
                "LIGHTNING_OPENGL_OFFSCREEN_PASS"
            } else {
                "LIGHTNING_OPENGL_OFFSCREEN_FAIL"
            }
        );
    }
    stage("returning_from_main");
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
