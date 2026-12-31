//! Module: lightning.tools.driver_package
//! Purpose: Assemble and sign the flat Windows graphics driver package for QemuGuestSetup.exe.
//! Created: 2026-10-09
//! Architecture: Publishes only signed driver data/binaries (`INF`, `CAT`, `CER`, `SYS`, `DLL`,
//! `JSON`) into `share/qemu-lightning/driver/`. No decoupled graphics setup executable or
//! PE-overlay self-extractor is emitted; `QemuGuestSetup.exe` installs everything directly.

use crate::{
    build::publish,
    layout::{reject_symlink, Layout},
    pe_sign::{
        CatalogEntry, CatalogMemberKind, CodeSigner, CAT_FILENAME, CERT_FILENAME, HARDWARE_ID,
        INF2CAT_OS_TARGETS,
    },
};
use std::{env, fs, io, path::Path};

fn present(path: &Path) -> bool {
    path.is_file() && path.metadata().map(|m| m.len() > 0).unwrap_or(false)
}

fn strip_missing_wow64_lines(inf_text: &str) -> String {
    let mut out = String::with_capacity(inf_text.len());
    for line in inf_text.lines() {
        let trimmed = line.trim();
        let is_wow = trimmed.contains("-x86.dll")
            || trimmed.contains("-x86.json")
            || trimmed.starts_with("HKR,,UserModeDriverNameWow,")
            || trimmed.starts_with("HKR,,VulkanDriverNameWow,");
        if !is_wow {
            out.push_str(line);
            out.push_str("\r\n");
        }
    }
    out
}

pub fn build(layout: &Layout) -> io::Result<()> {
    layout.prepare()?;
    let signer = CodeSigner::load_or_create(layout)?;
    let source = layout.source.join("lightning/graphics-driver");
    let graphics = layout
        .binaries
        .join("share/qemu-lightning/experimental-graphics");
    let inf_output = layout.scratch.join("driver-package-inf");
    fs::create_dir_all(&inf_output)?;
    let wddm = env::var("QLG_WDDM").unwrap_or_else(|_| "1_3".to_owned());
    let inf_source = crate::graphics_driver::package_inf(&source, &inf_output, &wddm)?;

    let required = [
        (
            layout
                .scratch
                .join("graphics-driver/QemuLightningGraphics.sys"),
            "QemuLightningGraphics.sys",
            true,
        ),
        (
            graphics.join("vulkan/QemuLightningVulkan.dll"),
            "QemuLightningVulkan.dll",
            true,
        ),
        (
            graphics.join("vulkan/QemuLightningVulkan.json"),
            "QemuLightningVulkan.json",
            false,
        ),
        (
            graphics.join("vulkan/QemuLightningD3D10.dll"),
            "QemuLightningD3D10.dll",
            true,
        ),
        (
            graphics.join("native-d3d12/QemuLightningD3D12Bootstrap.dll"),
            "QemuLightningD3D12Bootstrap.dll",
            true,
        ),
        (
            graphics.join("native-d3d12/QemuLightningShader.dll"),
            "QemuLightningShader.dll",
            true,
        ),
        (
            graphics.join("vulkan-loader/vulkan-1.dll"),
            "vulkan-1.dll",
            true,
        ),
    ];

    for (path, _, _) in &required {
        if !present(path) {
            return Err(io::Error::other(format!(
                "Missing {}; run ./build.sh --graphics-driver --guest-vulkan --native-d3d12 first",
                path.display()
            )));
        }
    }

    let wow64 = [
        (
            graphics.join("vulkan/QemuLightningD3D10-x86.dll"),
            "QemuLightningD3D10-x86.dll",
            true,
        ),
        (
            graphics.join("vulkan/QemuLightningVulkan-x86.dll"),
            "QemuLightningVulkan-x86.dll",
            true,
        ),
        (
            graphics.join("vulkan/QemuLightningVulkan-x86.json"),
            "QemuLightningVulkan-x86.json",
            false,
        ),
        (
            graphics.join("vulkan-loader/vulkan-1-x86.dll"),
            "vulkan-1-x86.dll",
            true,
        ),
    ];
    let include_wow64 = wow64.iter().all(|(path, _, _)| present(path));

    let staging = layout.scratch.join("qemu-lightning-driver");
    reject_symlink(&staging)?;
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    fs::create_dir_all(&staging)?;

    let raw_inf = fs::read_to_string(&inf_source)?;
    let final_inf = if include_wow64 {
        raw_inf
    } else {
        strip_missing_wow64_lines(&raw_inf)
    };
    let staged_inf = staging.join("QemuLightningGraphics.inf");
    fs::write(&staged_inf, final_inf.as_bytes())?;

    let mut catalog_entries = Vec::new();
    let (inf_sha1, inf_sha256) = CodeSigner::hash_flat_file(&staged_inf)?;
    catalog_entries.push(CatalogEntry {
        filename: "QemuLightningGraphics.inf".to_owned(),
        kind: CatalogMemberKind::Flat {
            sha1: inf_sha1,
            sha256: inf_sha256,
        },
    });

    for (src, name, is_pe) in required
        .iter()
        .chain(if include_wow64 { &wow64[..] } else { &[] })
    {
        publish(src, &staging, name)?;
        let staged = staging.join(name);
        let kind = if *is_pe {
            let (sha1, sha256) = signer.sign_pe_file(&staged)?;
            CatalogMemberKind::Pe { sha1, sha256 }
        } else {
            let (sha1, sha256) = CodeSigner::hash_flat_file(&staged)?;
            CatalogMemberKind::Flat { sha1, sha256 }
        };
        catalog_entries.push(CatalogEntry {
            filename: (*name).to_owned(),
            kind,
        });
    }

    let staged_cat = staging.join(CAT_FILENAME);
    signer.build_signed_catalog(
        &catalog_entries,
        INF2CAT_OS_TARGETS,
        HARDWARE_ID,
        &staged_cat,
    )?;
    publish(signer.cert_path(), &staging, CERT_FILENAME)?;
    publish(
        &source.join("driver-package.json"),
        &staging,
        "driver-package.json",
    )?;

    let share = layout.binaries.join("share/qemu-lightning");
    for legacy in ["setup.exe", "QemuGraphicsSetup.exe", "graphics.version"] {
        let stale = share.join(legacy);
        reject_symlink(&stale)?;
        if stale.is_file() {
            fs::remove_file(&stale)?;
        }
    }
    let destination = share.join("driver");
    reject_symlink(&destination)?;
    if destination.exists() {
        fs::remove_dir_all(&destination)?;
    }
    fs::create_dir_all(&destination)?;
    for entry in fs::read_dir(&staging)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            let name = entry.file_name();
            let name_str = name
                .to_str()
                .ok_or_else(|| io::Error::other("Invalid driver package filename"))?;
            if name_str.to_ascii_lowercase().ends_with(".exe") {
                return Err(io::Error::other(
                    "Driver directory must never contain decoupled .exe installers",
                ));
            }
            publish(&entry.path(), &destination, name_str)?;
        }
    }
    println!(
        "Signed flat Windows graphics driver package published to {} (installed by QemuGuestSetup.exe).",
        destination.display()
    );
    Ok(())
}
