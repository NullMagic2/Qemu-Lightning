// Module: qemu_lightning.opengl.build_cli
// Purpose: Pure-Rust Mesa/Khronos build & staging CLI replacing lightning/opengl/CMakeLists.txt.
// Created: 2026-12-25
// Architecture: Dispatches cleanly to builder::windows or builder::reactos using separated platform dirs.

use lightning_opengl::builder::{reactos, windows, BuildPaths, BuildProfile};
use std::path::PathBuf;
use std::process::ExitCode;

fn usage() -> ExitCode {
    eprintln!(
        "Usage: QemuLightningOpenGLBuild --profile win11-amd64|win11-x86|win10-amd64|win10-x86|win8-amd64|win8-x86|win7-amd64|win7-x86|reactos-i386|reactos-amd64 \\\n\
         \t--mesa-source DIR --staging DIR --build-dir DIR --package DIR \\\n\
         \t[--opengl-root DIR] [--meson PATH] [--ninja PATH] [--jobs N] [--system32 DIR]"
    );
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut profile: Option<BuildProfile> = None;
    let mut opengl_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut mesa_reference: Option<PathBuf> = None;
    let mut staging_dir: Option<PathBuf> = None;
    let mut build_dir: Option<PathBuf> = None;
    let mut package_dir: Option<PathBuf> = None;
    let mut meson_bin = PathBuf::from("meson");
    let mut ninja_bin = PathBuf::from("ninja");
    let mut system32_dir: Option<PathBuf> = None;
    let mut jobs: usize = 8;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--profile" => {
                i += 1;
                profile = args.get(i).and_then(|s| BuildProfile::parse(s));
            }
            "--opengl-root" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    opengl_root = PathBuf::from(v);
                }
            }
            "--mesa-source" => {
                i += 1;
                mesa_reference = args.get(i).map(PathBuf::from);
            }
            "--staging" => {
                i += 1;
                staging_dir = args.get(i).map(PathBuf::from);
            }
            "--build-dir" => {
                i += 1;
                build_dir = args.get(i).map(PathBuf::from);
            }
            "--package" => {
                i += 1;
                package_dir = args.get(i).map(PathBuf::from);
            }
            "--meson" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    meson_bin = PathBuf::from(v);
                }
            }
            "--ninja" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    ninja_bin = PathBuf::from(v);
                }
            }
            "--jobs" => {
                i += 1;
                if let Some(v) = args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    jobs = v.clamp(1, 16);
                }
            }
            "--system32" => {
                i += 1;
                system32_dir = args.get(i).map(PathBuf::from);
            }
            _ => return usage(),
        }
        i += 1;
    }

    let (Some(profile), Some(mesa_reference), Some(staging_dir), Some(build_dir), Some(package_dir)) =
        (profile, mesa_reference, staging_dir, build_dir, package_dir)
    else {
        return usage();
    };

    let paths = BuildPaths {
        opengl_root,
        mesa_reference,
        staging_dir,
        build_dir,
        package_dir,
        meson_bin,
        ninja_bin,
        jobs,
    };

    let result = match profile {
        BuildProfile::Windows { version, .. } => {
            windows::build_windows_mesa(&paths, version, profile)
        }
        BuildProfile::ReactosI386 | BuildProfile::ReactosAmd64 => {
            reactos::build_reactos_mesa(&paths, profile, system32_dir.as_deref())
        }
    };

    match result {
        Ok(()) => {
            println!("Built Lightning OpenGL ({:?}) into {}", profile, paths.package_dir.display());
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("Lightning OpenGL build failed: {err}");
            ExitCode::from(1)
        }
    }
}
