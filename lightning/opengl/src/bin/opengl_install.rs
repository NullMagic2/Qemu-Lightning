// Module: qemu_lightning.opengl.install
// Purpose: Install or remove owned app-local OpenGL files, or manage transactional ICD registration.
// Created: 2026-12-25
// Architecture: Pure-Rust replacement for install.cpp.

use lightning_opengl::deployment::{equal_files, matches_architecture, target_directory};
use lightning_opengl::icd_registration::{register_icd, unregister_icd};
use lightning_opengl::icd_validation::Architecture;
use lightning_opengl::runtime::{sibling_file, wide_slice_to_string};
use lightning_opengl::win_ffi::{sys, to_wide, FALSE, INVALID_FILE_ATTRIBUTES, TRUE};
use std::process::ExitCode;

const OWNED_FILES: [&str; 8] = [
    "opengl32.dll",
    "QemuLightningOpenGL.dll",
    "vulkan-1.dll",
    "QemuLightningVulkanLoader.dll",
    "QemuLightningVulkan.dll",
    "QemuLightningVulkan.json",
    "QemuLightningOpenGLRun.exe",
    "QemuLightningOpenGLAcceptance.exe",
];

fn is_pe_file(name: &str) -> bool {
    name.ends_with(".dll") || name.ends_with(".exe")
}

fn usage() -> ExitCode {
    eprintln!(
        "Usage: QemuLightningOpenGLInstall.exe --install|--uninstall APPLICATION_DIRECTORY\n       QemuLightningOpenGLInstall.exe --register-icd ABSOLUTE_PROTECTED_ICD_DLL\n       QemuLightningOpenGLInstall.exe --unregister-icd"
    );
    ExitCode::from(2)
}

fn install_app_local(directory: &str) -> ExitCode {
    let Some(target_dir) = target_directory(directory) else {
        eprintln!("Invalid or protected target directory: {directory}");
        return ExitCode::from(1);
    };
    let arch = Architecture::native();
    let mut pairs: Vec<(Vec<u16>, Vec<u16>, &str)> = Vec::with_capacity(OWNED_FILES.len());

    // Pre-validate every source PE architecture and verify no target collision before copying.
    for &name in &OWNED_FILES {
        let Ok(src_w) = sibling_file(name) else {
            eprintln!("Missing packaged runtime file: {name}");
            return ExitCode::from(1);
        };
        if is_pe_file(name) && !matches_architecture(&src_w, arch) {
            eprintln!("Packaged PE architecture mismatch: {name}");
            return ExitCode::from(1);
        }
        let dst = format!("{target_dir}\\{name}");
        let dst_w = to_wide(&dst);
        if unsafe { sys::GetFileAttributesW(dst_w.as_ptr()) } != INVALID_FILE_ATTRIBUTES {
            eprintln!("Refusing to overwrite existing file: {dst}");
            return ExitCode::from(1);
        }
        pairs.push((src_w, dst_w, name));
    }

    let mut copied: Vec<Vec<u16>> = Vec::new();
    for (src_w, dst_w, name) in pairs {
        if unsafe { sys::CopyFileW(src_w.as_ptr(), dst_w.as_ptr(), TRUE) } == FALSE {
            eprintln!("Failed to copy {name}: error {}", unsafe { sys::GetLastError() });
            for prev in copied {
                unsafe { sys::DeleteFileW(prev.as_ptr()) };
            }
            return ExitCode::from(1);
        }
        copied.push(dst_w);
    }
    println!("Installed {} Lightning OpenGL runtime files into {target_dir}.", copied.len());
    ExitCode::SUCCESS
}

fn uninstall_app_local(directory: &str) -> ExitCode {
    let Some(target_dir) = target_directory(directory) else {
        eprintln!("Invalid or protected target directory: {directory}");
        return ExitCode::from(1);
    };
    let mut to_remove: Vec<(Vec<u16>, String)> = Vec::new();
    for &name in &OWNED_FILES {
        let Ok(src_w) = sibling_file(name) else {
            eprintln!("Missing packaged reference file: {name}");
            return ExitCode::from(1);
        };
        let dst = format!("{target_dir}\\{name}");
        let dst_w = to_wide(&dst);
        if unsafe { sys::GetFileAttributesW(dst_w.as_ptr()) } == INVALID_FILE_ATTRIBUTES {
            continue;
        }
        if !equal_files(&src_w, &dst_w) {
            eprintln!(
                "Refusing to remove altered or foreign file: {dst} (package {})",
                wide_slice_to_string(&src_w)
            );
            return ExitCode::from(1);
        }
        to_remove.push((dst_w, dst));
    }
    for (dst_w, dst) in &to_remove {
        if unsafe { sys::DeleteFileW(dst_w.as_ptr()) } == FALSE {
            eprintln!("Failed to remove {dst}: error {}", unsafe { sys::GetLastError() });
            return ExitCode::from(1);
        }
    }
    println!("Removed {} owned Lightning OpenGL runtime files from {target_dir}.", to_remove.len());
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [flag, dir] if flag == "--install" => install_app_local(dir),
        [flag, dir] if flag == "--uninstall" => uninstall_app_local(dir),
        [flag, icd_path] if flag == "--register-icd" => {
            match register_icd(icd_path, Architecture::native()) {
                Ok(canonical) => {
                    println!("Registered Lightning OpenGL ICD: {canonical}");
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("ICD must be an architecture-matched QemuLightningOpenGL.dll with required exports under protected Program Files directories; error {err}.");
                    ExitCode::from(1)
                }
            }
        }
        [flag] if flag == "--unregister-icd" => match unregister_icd(Architecture::native()) {
            Ok(()) => {
                println!("Restored previous OpenGL ICD registration values.");
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("Failed to unregister Lightning OpenGL ICD: error {err}");
                ExitCode::from(1)
            }
        },
        _ => usage(),
    }
}
