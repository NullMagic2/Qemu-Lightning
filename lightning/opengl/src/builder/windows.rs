// Module: qemu_lightning.opengl.builder.windows
// Purpose: Pure-Rust Windows 10/11 Mesa staging, patching, and Meson/Ninja build driver.
// Created: 2026-12-25
// Architecture: Replaces windows-icd-adapter.cmake and windows-lifecycle-adapter.cmake,
// reading exclusively from lightning/opengl/shared/ and lightning/opengl/windows/.

use super::{
    append_text, apply_git_patch, copy_files, replace_checked, run_checked, stage_base_mesa,
    BuildPaths, BuildProfile,
};
use crate::windows::WindowsVersion;
use std::fs;
use std::process::Command;

const COMMON_WINDOWS_PATCHES: [(&str, &str); 4] = [
    ("windows-mrt-fetch.patch", "MRT framebuffer-fetch/barrier patch"),
    ("windows-depth-border.patch", "windows-depth-border.patch"),
    ("windows-front-preservation.patch", "windows-front-preservation.patch"),
    ("windows-fetch-alpha.patch", "windows-fetch-alpha.patch"),
];

pub fn apply_windows_adapters(
    paths: &BuildPaths,
    version: WindowsVersion,
    profile: BuildProfile,
) -> Result<(), String> {
    let caps = version.capabilities();
    let win_common_dir = paths.opengl_root.join("windows/common");
    let win_ver_dir = paths.opengl_root.join("windows").join(caps.dir_name);
    let staging = &paths.staging_dir;
    let wgl_target = staging.join("src/gallium/targets/wgl");
    let wgl_frontend = staging.join("src/gallium/frontends/wgl");
    let provenance_path = staging.join("lightning-opengl-provenance.txt");

    copy_files(
        &win_common_dir,
        &wgl_target,
        &[
            "windows_icd_runtime.hpp",
            "windows_runtime_lifecycle.hpp",
            "windows_runtime_lifecycle_shim.c",
            "windows_runtime_mesa.hpp",
        ],
    )?;

    // Wire minimal plain-C lifecycle shim (all policy/WSI/ICD runtime logic links from Rust staticlib).
    let wgl_meson = wgl_target.join("meson.build");
    replace_checked(
        &wgl_meson,
        "  ['wgl.c'],",
        "  ['wgl.c', 'windows_runtime_lifecycle_shim.c'],",
    )?;
    replace_checked(
        &wgl_meson,
        "    dep_ws2_32, idep_nir, idep_mesautil, driver_swrast,",
        "    cc.find_library('ntdll'), dep_ws2_32, idep_nir, idep_mesautil, driver_swrast,",
    )?;

    // Wire WGL bootstrap & lifecycle hooks.
    replace_checked(
        &wgl_target.join("wgl.c"),
        "#include \"stw_device.h\"",
        "#include \"stw_device.h\"\n#include \"windows_runtime_lifecycle.hpp\"",
    )?;
    replace_checked(
        &wgl_target.join("wgl.c"),
        "      stw_init(&stw_winsys);",
        "      ql_windows_runtime_register_winsys(&stw_winsys);\n      stw_init(&stw_winsys);",
    )?;
    replace_checked(
        &wgl_frontend.join("stw_device.c"),
        "#include \"stw_device.h\"",
        "#include \"stw_device.h\"\n#include \"../../targets/wgl/windows_icd_runtime.hpp\"",
    )?;
    replace_checked(
        &wgl_frontend.join("stw_device.c"),
        "   (void)ulVersion;\n   return true;",
        "   return ql_windows_icd_validate_version(ulVersion);",
    )?;
    replace_checked(
        &wgl_frontend.join("stw_device.c"),
        "bool\nstw_init_screen(HDC hdc)",
        "bool\nql_mesa_init_screen(HDC hdc)",
    )?;
    replace_checked(
        &wgl_frontend.join("stw_context.c"),
        "struct stw_context *\nstw_create_context_attribs(HDC hdc, INT iLayerPlane, struct stw_context *shareCtx,",
        "struct stw_context *\nql_mesa_create_context_attribs(HDC hdc, INT iLayerPlane, struct stw_context *shareCtx,",
    )?;
    replace_checked(
        &wgl_frontend.join("stw_context.c"),
        "BOOL APIENTRY\nDrvDeleteContext(DHGLRC dhglrc)",
        "BOOL APIENTRY\nql_mesa_delete_context(DHGLRC dhglrc)",
    )?;
    replace_checked(
        &wgl_frontend.join("stw_framebuffer.c"),
        "BOOL APIENTRY\nDrvSwapBuffers(HDC hdc)",
        "BOOL APIENTRY\nql_mesa_swap_buffers(HDC hdc)",
    )?;

    // Track TLS hooks for explicit module teardown.
    let tls = wgl_frontend.join("stw_tls.c");
    replace_checked(&tls, "stw_tls_data_create", "ql_windows_tls_data_create")?;
    replace_checked(&tls, "stw_tls_data_destroy", "ql_windows_tls_data_destroy")?;
    replace_checked(
        &tls,
        "static struct stw_tls_data *\nql_windows_tls_data_create(DWORD dwThreadId);",
        "extern struct stw_tls_data *\nql_windows_tls_data_create(DWORD dwThreadId);\nextern void ql_windows_tls_data_destroy(struct stw_tls_data *data);",
    )?;
    replace_checked(
        &tls,
        "static struct stw_tls_data *\nql_windows_tls_data_create(DWORD dwThreadId)\n{",
        "struct stw_tls_data *\nql_mesa_tls_data_create(DWORD dwThreadId)\n{",
    )?;
    replace_checked(
        &tls,
        "static void\nql_windows_tls_data_destroy(struct stw_tls_data *data)\n{",
        "void\nql_mesa_tls_data_destroy(struct stw_tls_data *data)\n{",
    )?;
    for (src, hdr) in [
        ("stw_device.c", "stw_device.h"),
        ("stw_context.c", "stw_context.h"),
        ("stw_tls.c", "stw_tls.h"),
        ("stw_framebuffer.c", "stw_framebuffer.h"),
    ] {
        let before = format!("#include \"{hdr}\"");
        let after = format!("{before}\n#include \"../../targets/wgl/windows_runtime_mesa.hpp\"");
        replace_checked(&wgl_frontend.join(src), &before, &after)?;
    }

    // Export lifecycle control API from both ICD and app-local opengl32.dll.
    append_text(
        &wgl_target.join("gallium_wgl.def.in"),
        "\nQemuLightningOpenGLGetStatus@4\nQemuLightningOpenGLShutdown@0\nQemuLightningOpenGLRecreate@0\n",
    )?;
    append_text(
        &staging.join("src/gallium/targets/libgl-gdi/opengl32.def.in"),
        "\nQemuLightningOpenGLGetStatus=QemuLightningOpenGL.QemuLightningOpenGLGetStatus\n\
         QemuLightningOpenGLShutdown=QemuLightningOpenGL.QemuLightningOpenGLShutdown\n\
         QemuLightningOpenGLRecreate=QemuLightningOpenGL.QemuLightningOpenGLRecreate\n",
    )?;

    // Two-phase Windows queue barrier fix (plain-C shim over Mesa's C11 util_barrier).
    copy_files(
        &win_common_dir,
        &staging.join("src/util"),
        &["windows_queue_barrier.hpp", "windows_queue_barrier_shim.c"],
    )?;
    replace_checked(
        &staging.join("src/util/meson.build"),
        "  'u_thread.c',",
        "  'u_thread.c',\n  'windows_queue_barrier_shim.c',",
    )?;
    replace_checked(
        &staging.join("src/util/u_thread.c"),
        "#include \"util/u_thread.h\"",
        "#include \"util/u_thread.h\"\n#include \"windows_queue_barrier.hpp\"",
    )?;

    // Module-relative native Vulkan loader & minor Zink/Mesa correctness fixes.
    replace_checked(
        &staging.join("src/gallium/drivers/zink/zink_screen.c"),
        "#define VK_LIBNAME \"vulkan-1.dll\"",
        "#define VK_LIBNAME \"QemuLightningVulkanLoader.dll\"\n#include \"../../targets/wgl/windows_icd_runtime.hpp\"",
    )?;
    replace_checked(
        &staging.join("src/gallium/drivers/zink/zink_screen.c"),
        "   screen->loader_lib = util_dl_open(VK_LIBNAME);",
        "#if DETECT_OS_WINDOWS\n   screen->loader_lib = ql_windows_open_vulkan_loader();\n#else\n   screen->loader_lib = util_dl_open(VK_LIBNAME);\n#endif",
    )?;
    replace_checked(
        &staging.join("src/compiler/spirv/vtn_cmat.c"),
        "      int nc = glsl_get_vector_elements(field->type);",
        "      int nc = glsl_get_vector_elements(field->type);\n      (void)nc;",
    )?;
    replace_checked(
        &staging.join("src/gallium/drivers/zink/zink_kopper.c"),
        "      cswap->images[i].readback = screen->base.resource_create(&screen->base, &templ);",
        "      cswap->images[i].readback = screen->base.resource_create(&screen->base, &templ);\n      cswap->images[i].readback_needs_update = true;",
    )?;
    replace_checked(
        &staging.join("src/mesa/main/texcompress.c"),
        "   if (_mesa_is_gles3(ctx)) {\n      formats[n++] = GL_COMPRESSED_SRGB8_ETC2;",
        "   if (_mesa_is_gles3_compatible(ctx)) {\n      formats[n++] = GL_COMPRESSED_SRGB8_ETC2;",
    )?;

    append_text(
        &provenance_path,
        &format!(
            "Native Windows profile: {} ({})\nModule-relative native Vulkan loader; no NT5 adapters or software drivers.\n",
            caps.dir_name,
            profile.arch_label()
        ),
    )?;
    for (patch_name, label) in COMMON_WINDOWS_PATCHES {
        let hash = apply_git_patch(staging, &win_common_dir.join(patch_name))?;
        append_text(&provenance_path, &format!("{label} SHA256: {hash}\n"))?;
    }
    for &(patch_name, label) in version.extra_patches() {
        let hash = apply_git_patch(staging, &win_ver_dir.join(patch_name))?;
        append_text(&provenance_path, &format!("{label} SHA256: {hash}\n"))?;
    }
    Ok(())
}

pub fn build_windows_mesa(
    paths: &BuildPaths,
    version: WindowsVersion,
    profile: BuildProfile,
) -> Result<(), String> {
    let caps = version.capabilities();
    stage_base_mesa(paths)?;
    apply_windows_adapters(paths, version, profile)?;
    let cross_file = paths.opengl_root.join("shared").join(profile.cross_file());
    let min_win_arg = format!("-Dmin-windows-version={}", caps.mesa_min_windows_version);

    run_checked(
        Command::new(&paths.meson_bin)
            .args(["setup", "--reconfigure"])
            .arg(&paths.build_dir)
            .arg(&paths.staging_dir)
            .arg("--cross-file")
            .arg(&cross_file)
            .arg(&min_win_arg)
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
                "-Dgallium-wgl-dll-name=QemuLightningOpenGL",
            ]),
        "meson setup (Windows Mesa)",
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
        "ninja build (Windows Mesa)",
    )?;

    fs::create_dir_all(&paths.package_dir).map_err(|e| format!("mkdir package: {e}"))?;
    for (src, name) in [
        ("src/gallium/targets/wgl/QemuLightningOpenGL.dll", "QemuLightningOpenGL.dll"),
        ("src/gallium/targets/libgl-gdi/opengl32.dll", "opengl32.dll"),
    ] {
        fs::copy(paths.build_dir.join(src), paths.package_dir.join(name))
            .map_err(|e| format!("install {name}: {e}"))?;
    }
    fs::copy(
        paths.staging_dir.join("lightning-opengl-provenance.txt"),
        paths.package_dir.join("lightning-opengl-provenance.txt"),
    )
    .map_err(|e| format!("install provenance: {e}"))?;
    Ok(())
}
