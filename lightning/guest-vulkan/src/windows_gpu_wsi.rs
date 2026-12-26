//! Module: lightning.guest_vulkan.windows_gpu_wsi
//! Purpose: Stage the pinned native Windows GPU presentation boundary.
//! Created: 2026-11-08
//! Architecture: Maintained Mesa patch and pure-Rust WSI bridge; no dependency edits.
use std::{fs, io, path::Path, process::Command};

pub const MESA_COMMIT: &str = "ed458ffac6f410e6f03e54d17f47e8aeb55fe3a1";

pub fn git_text(mesa: &Path, arguments: &[&str]) -> io::Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(mesa)
        .args(arguments)
        .output()?;

    if !output.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }
    String::from_utf8(output.stdout).map_err(io::Error::other)
}

pub fn original(mesa: &Path, relative: &str) -> io::Result<String> {
    git_text(mesa, &["show", &format!("{MESA_COMMIT}:{relative}")])
}

pub fn stage(mesa: &Path, sources: &Path) -> io::Result<()> {
    for relative in [
        "src/vulkan/wsi/wsi_common.h",
        "src/vulkan/wsi/wsi_common.c",
        "src/virtio/vulkan/vn_wsi.c",
        "src/virtio/vulkan/vn_command_buffer.c",
    ] {
        fs::write(mesa.join(relative), original(mesa, relative)?)?;
    }
    let patch = mesa.join("lightning-windows-gpu-wsi.patch");
    fs::write(&patch, include_str!("../windows-gpu-wsi.patch"))?;
    for check in [true, false] {
        let mut command = Command::new("git");
        command.arg("-C").arg(mesa).arg("apply");
        if check {
            command.arg("--check");
        }
        let output = command.arg(&patch).output()?;
        if !output.status.success() {
            return Err(io::Error::other(
                String::from_utf8_lossy(&output.stderr).into_owned(),
            ));
        }
    }
    let opengl = sources
        .parent()
        .ok_or_else(|| io::Error::other("Missing Lightning parent"))?
        .join("opengl");
    let header = {
        let common = opengl.join("windows/common/windows_wsi_bridge.h");
        if common.is_file() {
            common
        } else {
            opengl.join("windows_wsi_bridge.h")
        }
    };
    fs::copy(header, mesa.join("src/vulkan/wsi/windows_wsi_bridge.h"))?;
    Ok(())
}
