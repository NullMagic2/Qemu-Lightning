// Module: qemu_lightning.opengl.builder.reactos
// Purpose: Pure-Rust ReactOS NT5 Mesa/Vulkan-Loader/Venus build orchestrator and PE import audit driver.
// Created: 2026-12-25
// Architecture: Replaces prepare-loader.cmake, prepare-venus.cmake, sync-venus-adapters.cmake,
// and reactos-venus-build.cmake, reading strictly from lightning/opengl/shared/ and lightning/opengl/reactos/.

use super::{
    append_text, apply_git_patch, copy_files, export_git_snapshot, replace_checked, run_checked,
    stage_base_mesa, BuildPaths, BuildProfile, VULKAN_HEADERS_COMMIT, VULKAN_LOADER_COMMIT,
};
use crate::import_audit::audit_package_imports;
use std::fs;
use std::path::Path;
use std::process::Command;

pub fn stage_reactos_vulkan_loader(
    opengl_root: &Path,
    loader_reference: &Path,
    headers_reference: &Path,
    loader_staging: &Path,
    headers_staging: &Path,
) -> Result<(), String> {
    export_git_snapshot(loader_reference, VULKAN_LOADER_COMMIT, loader_staging)?;
    export_git_snapshot(headers_reference, VULKAN_HEADERS_COMMIT, headers_staging)?;

    // Patch optional DXGI discovery in Khronos loader to fall back to Rust ql_reactos_missing_dxgi_factory.
    let loader_windows = loader_staging.join("loader/loader_windows.c");
    let dxgi_assign = "dxgi_module == NULL ? NULL : (PFN_CreateDXGIFactory1)(void *)GetProcAddress(dxgi_module, \"CreateDXGIFactory1\");";
    replace_checked(
        &loader_windows,
        "#include <dxgi1_6.h>",
        "#include <dxgi1_6.h>\n#include \"reactos_dxgi_factory.hpp\"",
    )?;
    replace_checked(
        &loader_windows,
        dxgi_assign,
        &format!(
            "{dxgi_assign}\n    if (fpCreateDXGIFactory1 == NULL) fpCreateDXGIFactory1 = ql_reactos_missing_dxgi_factory;"
        ),
    )?;
    copy_files(
        &opengl_root.join("reactos/adapters"),
        &loader_staging.join("loader"),
        &["reactos_crt.h", "reactos_dxgi_factory.hpp"],
    )?;

    let provenance = format!(
        "Khronos Vulkan-Loader commit: {VULKAN_LOADER_COMMIT}\n\
         Khronos Vulkan-Headers commit: {VULKAN_HEADERS_COMMIT}\n\
         Pure-Rust NT5 CRT/DXGI staticlib (lightning-opengl) linked directly.\n\
         Missing DXGI returns no interface; manifest discovery remains active.\n\
         Loader imports reuse target ReactOS kernel32_vista.dll.\n"
    );
    fs::write(loader_staging.join("lightning-loader-provenance.txt"), provenance)
        .map_err(|e| format!("write loader provenance: {e}"))?;
    Ok(())
}

pub fn build_reactos_mesa(
    paths: &BuildPaths,
    profile: BuildProfile,
    system32_dir: Option<&Path>,
) -> Result<(), String> {
    stage_base_mesa(paths)?;
    let reactos_dir = paths.opengl_root.join("reactos");
    let patches_dir = reactos_dir.join("patches");
    let adapters_dir = reactos_dir.join("adapters");
    let patch_hash = apply_git_patch(&paths.staging_dir, &patches_dir.join("reactos-mesa.patch"))?;

    let provenance_path = paths.staging_dir.join("lightning-opengl-provenance.txt");
    append_text(
        &provenance_path,
        &format!(
            "ReactOS {} Meson capability patch SHA256: {patch_hash}\n\
             Mesa min-windows-version: 7 (WINDOWS_NO_FUTEX)\n\
             Synchronization provider: target ReactOS kernel32_vista.dll + Rust NT5 policy\n",
            profile.arch_label()
        ),
    )?;

    copy_files(
        &adapters_dir,
        &paths.staging_dir.join("src/gallium/targets/wgl"),
        &[
            "reactos_icd_bootstrap.hpp",
            "reactos_swap_interval.hpp",
        ],
    )?;

    let cross_file = paths.opengl_root.join("shared").join(profile.cross_file());
    run_checked(
        Command::new(&paths.meson_bin)
            .args(["setup", "--reconfigure"])
            .arg(&paths.build_dir)
            .arg(&paths.staging_dir)
            .arg("--cross-file")
            .arg(&cross_file)
            .args([
                "--wrap-mode=nodownload",
                "--buildtype=release",
                "-Dplatforms=windows",
                "-Dgallium-drivers=zink",
                "-Dvulkan-drivers=[]",
                "-Dllvm=disabled",
                "-Dglx=disabled",
                "-Degl=disabled",
                "-Dgles1=disabled",
                "-Dgles2=disabled",
                "-Dglvnd=disabled",
                "-Dbuild-tests=false",
                "-Dlibunwind=disabled",
                "-Dzstd=disabled",
                "-Dzlib=disabled",
                "-Dvalgrind=disabled",
                "-Dvideo-codecs=[]",
                "-Dexpat=disabled",
                "-Dmin-windows-version=7",
                "-Dgallium-wgl-dll-name=QemuLightningOpenGL",
            ]),
        "meson setup (ReactOS Mesa)",
    )?;
    run_checked(
        Command::new(&paths.ninja_bin)
            .arg("-C")
            .arg(&paths.build_dir)
            .arg("-j")
            .arg(paths.jobs.to_string())
            .args([
                "src/gallium/targets/wgl/QemuLightningOpenGL.dll",
                "src/gallium/targets/libgl-gdi/opengl32.dll",
            ]),
        "ninja build (ReactOS Mesa)",
    )?;

    fs::create_dir_all(&paths.package_dir).map_err(|e| format!("mkdir package: {e}"))?;
    for (src, name) in [
        ("src/gallium/targets/wgl/QemuLightningOpenGL.dll", "QemuLightningOpenGL.dll"),
        ("src/gallium/targets/libgl-gdi/opengl32.dll", "opengl32.dll"),
    ] {
        fs::copy(paths.build_dir.join(src), paths.package_dir.join(name))
            .map_err(|e| format!("install {name}: {e}"))?;
    }

    if let Some(sys32) = system32_dir {
        let modules = vec!["opengl32.dll".to_string(), "QemuLightningOpenGL.dll".to_string()];
        let report = audit_package_imports(&paths.package_dir, sys32, profile.arch_label(), &modules)?;
        let report_path = paths.package_dir.join("reactos-opengl-import-audit.txt");
        let mut text = report.lines.join("\n");
        text.push('\n');
        fs::write(&report_path, text).map_err(|e| format!("write audit report: {e}"))?;
        if !report.failures.is_empty() {
            return Err(format!(
                "ReactOS static PE import audit failed with {} issue(s)",
                report.failures.len()
            ));
        }
    }
    Ok(())
}
