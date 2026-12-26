//! Module: lightning.direct3d_bridge.package_runtime
//! Purpose: Package exact DXVK binaries, matching sources, notices, and pure-Rust native fixture.
//! Created: 2026-10-09
//! Architecture: Uses shared pure-Rust `packaging` helpers (`sha256_file`, `write_and_verify_sha256sums`,
//! `report_scalar`) and bundles the pure-Rust `lightning-direct3d-bridge` fixture sources.

use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
};

use lightning_direct3d_bridge::packaging::{
    checked_output, copy_file, fail, quote_json, report_scalar, sha256_file,
    write_and_verify_sha256sums,
};

const RELEASE: &str = "3.1.1";
const COMMIT: &str = "b1a1c99ab52b687cf950d62c88bc2fa316b41663";
const SOURCE_PREFIX: &str = "dxvk-3.1.1/";
const DEPENDENCIES: &[(&str, &str, &str)] = &[
    ("include/native/directx", "9df86f2341616ef1888ae59919feaa6d4fad693d", "https://github.com/Joshua-Ashton/mingw-directx-headers"),
    ("include/spirv", "04f10f650d514df88b76d25e83db360142c7b174", "https://github.com/KhronosGroup/SPIRV-Headers"),
    ("include/vulkan", "8864cdc896bbc2a9b6eb36b3218fc9ef57908d77", "https://github.com/KhronosGroup/Vulkan-Headers"),
    ("subprojects/dxbc-spirv", "bf14419e5fa7eacb817b7b632f03cb61d61bbad7", "https://github.com/doitsujin/dxbc-spirv"),
    ("subprojects/dxbc-spirv/submodules/spirv_headers", "c8ad050fcb29e42a2f57d9f59e97488f465c436d", "https://github.com/KhronosGroup/SPIRV-Headers"),
    ("subprojects/libdisplay-info", "275e6459c7ab1ddd4b125f28d0440716e4888078", "https://github.com/doitsujin/libdisplay-info"),
];

fn archive(source: &Path, destination: &Path, scratch: &Path) -> io::Result<()> {
    let tar = scratch.join("dxvk-source.tar");
    checked_output(
        Command::new("git")
            .arg("-C")
            .arg(source)
            .args(["archive", "--format=tar", "--prefix"])
            .arg(SOURCE_PREFIX)
            .arg("--output")
            .arg(&tar)
            .arg("HEAD"),
    )?;
    for (index, (path, _, _)) in DEPENDENCIES.iter().enumerate() {
        let addition = scratch.join(format!("dependency-{index}.tar"));
        checked_output(
            Command::new("git")
                .arg("-C")
                .arg(source.join(path))
                .args(["archive", "--format=tar", "--prefix"])
                .arg(format!("{SOURCE_PREFIX}{path}/"))
                .arg("--output")
                .arg(&addition)
                .arg("HEAD"),
        )?;
        checked_output(
            Command::new("tar")
                .arg("--concatenate")
                .arg("--file")
                .arg(&tar)
                .arg(&addition),
        )?;
        fs::remove_file(addition)?;
    }
    checked_output(Command::new("gzip").args(["-n", "-9"]).arg(&tar))?;
    fs::rename(tar.with_extension("tar.gz"), destination)?;
    Ok(())
}

fn evidence(workspace: &Path, destination: &Path, name: &str, shader: bool) -> io::Result<()> {
    let path = workspace.join("outputs/GPU-driver-development").join(name);
    let report = fs::read_to_string(&path)?;
    let passed = report_scalar(&report, "NativeWindows") == Some("true")
        && report_scalar(&report, "Exit") == Some("0")
        && report_scalar(&report, "TimedOut") == Some("false")
        && report.contains("PASS: genuine DXVK 3.1.1 mandatory physical Vulkan requirements.");
    let ordinary = report_scalar(&report, "Elevated") == Some("false")
        && report_scalar(&report, "SessionId")
            .and_then(|value| value.parse::<u32>().ok())
            .is_some_and(|value| value > 0)
        && report.contains(
            "PASS: native guest Vulkan-backed public D3D11CreateDevice, texture/RTV/shader/state creation, Draw, CopyResource and Map on the explicitly selected adapter.",
        );
    if !passed || (shader && !ordinary) {
        return Err(fail(format!(
            "Required native acceptance evidence did not pass: {name}"
        )));
    }
    copy_file(&path, &destination.join("acceptance").join(name))
}

fn main() -> io::Result<()> {
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    if arguments.len() != 5 {
        return Err(fail(
            "Usage: package_runtime WORKSPACE PINNED_SOURCE DXVK_BUILD SMOKE_BUNDLE NEW_DESTINATION",
        ));
    }
    let workspace = fs::canonicalize(&arguments[0])?;
    let source = fs::canonicalize(&arguments[1])?;
    let build = fs::canonicalize(&arguments[2])?;
    let fixture = fs::canonicalize(&arguments[3])?;
    let destination = PathBuf::from(&arguments[4]);
    if destination.exists() {
        return Err(fail("Bundle destination already exists"));
    }
    let authored = workspace.join("lightning/direct3d-bridge");
    let scratch = destination.with_extension("packaging");
    if scratch.exists() {
        return Err(fail("Packaging scratch already exists"));
    }
    fs::create_dir_all(&scratch)?;
    let scratch = fs::canonicalize(scratch)?;

    let stage_exe = env::current_exe()?
        .parent()
        .map(|p| p.join("stage_dxvk"))
        .filter(|p| p.is_file())
        .ok_or_else(|| fail("stage_dxvk sibling binary not found"))?;
    checked_output(
        Command::new(stage_exe)
            .arg(&source)
            .arg(&build)
            .arg(&destination)
            .arg("x86_64-w64-mingw32-objdump"),
    )?;
    let destination = fs::canonicalize(destination)?;
    fs::create_dir(destination.join("licenses"))?;
    for entry in fs::read_dir(&destination)? {
        let entry = entry?;
        let fname = entry.file_name().to_string_lossy().into_owned();
        if fname.ends_with("LICENSE.txt") || fname.contains("Headers-") {
            fs::rename(entry.path(), destination.join("licenses").join(fname))?;
        }
    }
    for (input, name) in [
        (PathBuf::from("/usr/share/common-licenses/GPL-3"), "GPL-3.txt"),
        (PathBuf::from("/usr/share/common-licenses/LGPL-3"), "LGPL-3.txt"),
        (PathBuf::from("/usr/share/common-licenses/LGPL-2.1"), "LGPL-2.1.txt"),
        (PathBuf::from("/usr/share/common-licenses/GPL-2"), "GPL-2.txt"),
    ] {
        if input.is_file() {
            copy_file(&input, &destination.join("licenses").join(name))?;
        }
    }

    copy_file(
        &fixture.join("LightningD3dBridgeSmoke.exe"),
        &destination.join("LightningD3dBridgeSmoke.exe"),
    )?;
    if fixture.join("dxvk_requirements.rs").is_file() {
        copy_file(
            &fixture.join("dxvk_requirements.rs"),
            &destination.join("fixture-source/dxvk_requirements.rs"),
        )?;
    }
    for rel in [
        "Cargo.toml",
        "src/lib.rs",
        "src/win_ffi.rs",
        "src/d3d_common.rs",
        "src/pixel_verify.rs",
        "src/requirements.rs",
        "src/vulkan_probe.rs",
        "src/packaging.rs",
        "src/bin/native_smoke.rs",
        "src/bin/generate_requirements.rs",
        "src/bin/build_fixture.rs",
        "src/bin/stage_dxvk.rs",
        "src/bin/package_runtime.rs",
    ] {
        copy_file(
            &authored.join(rel),
            &destination.join("fixture-source").join(rel),
        )?;
    }

    for name in [
        "meson-logs/meson-log.txt",
        "meson-logs/meson-setup.txt",
        "meson-info/intro-buildoptions.json",
        "version.h",
        "buildenv.h",
    ] {
        copy_file(
            &build.join(name),
            &destination.join("build-recipe").join(name),
        )?;
    }
    archive(&source, &destination.join("dxvk-source.tar.gz"), &scratch)?;
    evidence(
        &workspace,
        &destination,
        "native-windows-d3d-probe-acceptance.json",
        false,
    )?;
    evidence(
        &workspace,
        &destination,
        "native-windows-d3d-acceptance.json",
        true,
    )?;

    let dependencies = DEPENDENCIES
        .iter()
        .map(|(path, commit, url)| {
            format!(
                "{{\"path\":{},\"commit\":{},\"upstream\":{}}}",
                quote_json(path),
                quote_json(commit),
                quote_json(url)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let archive_sha = sha256_file(&destination.join("dxvk-source.tar.gz"))?;
    let provenance = format!(
        "{{\n  \"schema_version\":1,\n  \"release\":\"{RELEASE}\",\n  \"upstream\":\"https://github.com/doitsujin/dxvk\",\n  \"commit\":\"{COMMIT}\",\n  \"source_archive\":\"dxvk-source.tar.gz\",\n  \"source_sha256\":{},\n  \"upstream_code_modified\":false,\n  \"native_x64_exports_verified\":true,\n  \"target\":\"native Windows x86_64\",\n  \"scope\":\"Application Direct3D11 translation through genuine guest Vulkan\",\n  \"native_physical_compatibility_verified\":true,\n  \"native_guest_d3d_draw_verified\":true,\n  \"system_microsoft_runtime_umd_verified\":false,\n  \"physical_compatibility_report\":\"acceptance/native-windows-d3d-probe-acceptance.json\",\n  \"native_d3d_report\":\"acceptance/native-windows-d3d-acceptance.json\",\n  \"dependencies\":[{dependencies}]\n}}\n",
        quote_json(&archive_sha)
    );
    fs::write(destination.join("provenance.json"), provenance)?;
    let _ = fs::remove_file(destination.join("prototype.json"));
    fs::write(destination.join("BUILD.txt"), BUILD_RECIPE)?;
    write_and_verify_sha256sums(&destination)?;
    fs::remove_dir_all(scratch)?;
    println!("{}", destination.display());
    Ok(())
}

const BUILD_RECIPE: &str = r#"QEMU Lightning application Direct3D 11 bridge: DXVK 3.1.1 native x64

Runtime files: d3d11.dll, dxgi.dll and LightningD3dBridgeSmoke.exe. The genuine
Windows Vulkan loader and guest Venus ICD are separate artifacts. Copy runtime
files only beside the selected application; no global/System32 installation or
Vulkan registry edits are part of this bundle.

Verify every regular file against SHA256SUMS before use or publication.
fixture-source contains the pure-Rust lightning-direct3d-bridge crate and
dxvk_requirements.rs; rebuild with:
  cargo build --release --offline -p lightning-direct3d-bridge --bin native_smoke --target x86_64-pc-windows-gnu
"#;
