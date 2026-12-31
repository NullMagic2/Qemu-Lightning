//! Module: lightning.tools.driver_package
//! Purpose: Assemble the Windows driver package and emit self-extracting setup.exe in pure Rust.
//! Created: 2026-10-09
//! Architecture: Collects the miniport image, INF, ICD, the native 64-bit Rust setup engine
//! (`QemuLightningDriverInstall.exe`) and optional loader/Direct3D bridge DLLs, then packs them
//! into a single self-extracting `setup.exe` (`QLPKG001` footer) with zero NSIS/PowerShell dependency.
use crate::{
    build::publish,
    layout::{reject_symlink, Layout},
};
use std::{
    env, fs,
    io::{self, Write},
    path::Path,
};

const PACKAGE_NAME: &str = "qemu-lightning-driver";
const SETUP_NAME: &str = "setup.exe";
const SFX_MAGIC: &[u8; 8] = b"QLPKG001";

fn present(path: &Path) -> bool {
    path.is_file() && path.metadata().map(|m| m.len() > 0).unwrap_or(false)
}

fn pack_sfx(stub_exe: &Path, files: &[(&Path, &str)], output_exe: &Path) -> io::Result<()> {
    let stub = fs::read(stub_exe)?;
    let archive_offset = stub.len() as u64;
    let mut out = fs::File::create(output_exe)?;
    out.write_all(&stub)?;
    out.write_all(&(files.len() as u32).to_le_bytes())?;
    for (src, rel) in files {
        let data = fs::read(src)?;
        let rel_bytes = rel.as_bytes();
        out.write_all(&(rel_bytes.len() as u32).to_le_bytes())?;
        out.write_all(rel_bytes)?;
        out.write_all(&(data.len() as u64).to_le_bytes())?;
        out.write_all(&data)?;
    }
    out.write_all(&archive_offset.to_le_bytes())?;
    out.write_all(SFX_MAGIC)?;
    out.flush()
}

pub fn build(layout: &Layout) -> io::Result<()> {
    layout.prepare()?;
    let source = layout.source.join("lightning/graphics-driver");
    let graphics = layout
        .binaries
        .join("share/qemu-lightning/experimental-graphics");
    let inf_output = layout.scratch.join("driver-package-inf");
    fs::create_dir_all(&inf_output)?;
    let wddm = env::var("QLG_WDDM").unwrap_or_else(|_| "1_3".to_owned());
    let inf = crate::graphics_driver::package_inf(&source, &inf_output, &wddm)?;
    let installer_stub = graphics.join("QemuLightningDriverInstall.exe");
    let required = [
        (
            graphics.join("QemuLightningSingleDisplay.exe"),
            "QemuLightningSingleDisplay.exe",
        ),
        (installer_stub.clone(), "QemuLightningDriverInstall.exe"),
        (
            layout
                .scratch
                .join("graphics-driver/QemuLightningGraphics.sys"),
            "QemuLightningGraphics.sys",
        ),
        (inf, "QemuLightningGraphics.inf"),
        (source.join("driver-package.json"), "driver-package.json"),
        (
            graphics.join("vulkan/QemuLightningVulkan.dll"),
            "QemuLightningVulkan.dll",
        ),
        (
            graphics.join("vulkan/QemuLightningVulkan.json"),
            "QemuLightningVulkan.json",
        ),
        (
            graphics.join("vulkan/QemuLightningD3D10.dll"),
            "QemuLightningD3D10.dll",
        ),
        (
            graphics.join("native-d3d12/QemuLightningD3D12Bootstrap.dll"),
            "QemuLightningD3D12Bootstrap.dll",
        ),
        (
            graphics.join("native-d3d12/QemuLightningShader.dll"),
            "QemuLightningShader.dll",
        ),
        (
            graphics.join("native-d3d12/QemuLightningD3D12Probe.exe"),
            "QemuLightningD3D12Probe.exe",
        ),
        (graphics.join("vulkan-loader/vulkan-1.dll"), "vulkan-1.dll"),
    ];

    for (path, _) in &required {
        if !present(path) {
            return Err(io::Error::other(format!(
                "Missing {}; run ./build.sh --graphics-driver --guest-vulkan --native-d3d12 first",
                path.display()
            )));
        }
    }
    let package = layout.scratch.join(PACKAGE_NAME);
    reject_symlink(&package)?;
    if package.exists() {
        fs::remove_dir_all(&package)?;
    }
    fs::create_dir_all(package.join("direct3d"))?;
    let mut bundle: Vec<(std::path::PathBuf, &'static str)> = Vec::new();
    for (path, name) in &required {
        publish(path, &package, name)?;
        bundle.push((path.clone(), *name));
    }
    let optional = [
        (
            graphics.join("vulkan/QemuLightningD3D10-x86.dll"),
            "QemuLightningD3D10-x86.dll",
        ),
        (
            graphics.join("vulkan/QemuLightningVulkan-x86.dll"),
            "QemuLightningVulkan-x86.dll",
        ),
        (
            graphics.join("vulkan/QemuLightningVulkan-x86.json"),
            "QemuLightningVulkan-x86.json",
        ),
        (
            graphics.join("vulkan-loader/vulkan-1-x86.dll"),
            "vulkan-1-x86.dll",
        ),
        (
            graphics.join("direct3d-bridge/d3d11.dll"),
            "direct3d/d3d11.dll",
        ),
        (
            graphics.join("direct3d-bridge/dxgi.dll"),
            "direct3d/dxgi.dll",
        ),
    ];

    for (path, name) in &optional {
        if present(path) {
            let target = package.join(name);
            publish(
                path,
                target.parent().unwrap(),
                target.file_name().unwrap().to_str().unwrap(),
            )?;
            bundle.push((path.clone(), *name));
        } else {
            println!("Optional {} not built; the installer skips it.", name);
        }
    }
    let inf_text = fs::read_to_string(package.join("QemuLightningGraphics.inf"))?;
    let driver_version = inf_text
        .lines()
        .find_map(|line| {
            let rest = line.trim().strip_prefix("DriverVer")?.trim_start().strip_prefix('=')?;
            let (_, ver) = rest.split_once(',')?;
            Some(ver.split(';').next().unwrap_or("").trim().to_owned())
        })
        .ok_or_else(|| io::Error::other("QemuLightningGraphics.inf missing DriverVer"))?;
    let setup = layout.scratch.join(SETUP_NAME);
    let refs: Vec<(&Path, &str)> = bundle.iter().map(|(p, n)| (p.as_path(), *n)).collect();
    pack_sfx(&installer_stub, &refs, &setup)?;
    let destination = layout.binaries.join("share/qemu-lightning");
    publish(&setup, &destination, SETUP_NAME)?;
    publish(&setup, &destination, "QemuGraphicsSetup.exe")?;
    let version_file = layout.scratch.join("graphics.version");
    fs::write(&version_file, format!("{driver_version}\n"))?;
    publish(&version_file, &destination, "graphics.version")?;
    println!(
        "Pure-Rust 64-bit Windows installer published to {}. Run it inside the guest.",
        destination.join(SETUP_NAME).display()
    );
    Ok(())
}
