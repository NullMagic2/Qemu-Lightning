// Module: qemu_lightning.opengl.builder
// Purpose: Pure-Rust Mesa/Khronos dependency stager, patcher, and build orchestrator.
// Created: 2026-12-25
// Architecture: Replaces CMakeLists.txt, prepare-*.cmake, sync-venus-adapters.cmake,
// windows-*-adapter.cmake, reactos-venus-build.cmake, and audit-reactos-imports.cmake.

pub mod reactos;
pub mod windows;

use crate::windows::WindowsVersion;
use lightning_protocol::sha256::Sha256;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const MESA_PINNED_COMMIT: &str = "ed458ffac6f410e6f03e54d17f47e8aeb55fe3a1";
pub const VULKAN_LOADER_COMMIT: &str = "6a5ae1ea5f55d52be776663dc7f765f5a8502e4c";
pub const VULKAN_HEADERS_COMMIT: &str = "c46850864f4661461b0f6cb9922c058ffea4915e";
pub const VENUS_PROTOCOL_COMMIT: &str = "ca19b6358d7cc491bc3e4de76f04c6700876a8fa";
pub const DIRECTX_HEADERS_COMMIT: &str = "9e393d6d8a3b30dcc6f2806ef604ec16a27b0d7e";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildProfile {
    Windows { version: WindowsVersion, is_64bit: bool },
    ReactosI386,
    ReactosAmd64,
}

impl BuildProfile {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "windows-amd64" | "win11-amd64" => Some(Self::Windows { version: WindowsVersion::Win11, is_64bit: true }),
            "windows-x86" | "win11-x86" => Some(Self::Windows { version: WindowsVersion::Win11, is_64bit: false }),
            "win10-amd64" => Some(Self::Windows { version: WindowsVersion::Win10, is_64bit: true }),
            "win10-x86" => Some(Self::Windows { version: WindowsVersion::Win10, is_64bit: false }),
            "win8-amd64" => Some(Self::Windows { version: WindowsVersion::Win8, is_64bit: true }),
            "win8-x86" => Some(Self::Windows { version: WindowsVersion::Win8, is_64bit: false }),
            "win7-amd64" => Some(Self::Windows { version: WindowsVersion::Win7, is_64bit: true }),
            "win7-x86" => Some(Self::Windows { version: WindowsVersion::Win7, is_64bit: false }),
            "reactos-i386" => Some(Self::ReactosI386),
            "reactos-amd64" => Some(Self::ReactosAmd64),
            _ => None,
        }
    }

    pub const fn cross_file(self) -> &'static str {
        match self {
            Self::Windows { is_64bit: true, .. } | Self::ReactosAmd64 => "mingw-amd64.ini",
            Self::Windows { is_64bit: false, .. } | Self::ReactosI386 => "mingw-i386.ini",
        }
    }

    pub const fn arch_label(self) -> &'static str {
        match self {
            Self::Windows { is_64bit: true, .. } | Self::ReactosAmd64 => "amd64",
            Self::Windows { is_64bit: false, .. } => "x86",
            Self::ReactosI386 => "i386",
        }
    }
}

pub struct BuildPaths {
    pub opengl_root: PathBuf,
    pub mesa_reference: PathBuf,
    pub staging_dir: PathBuf,
    pub build_dir: PathBuf,
    pub package_dir: PathBuf,
    pub meson_bin: PathBuf,
    pub ninja_bin: PathBuf,
    pub jobs: usize,
}

pub fn sha256_file_hex(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    let mut h = Sha256::new();
    h.update(&bytes);
    let digest = h.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}

pub fn run_checked(cmd: &mut Command, label: &str) -> Result<(), String> {
    let status = cmd
        .status()
        .map_err(|e| format!("{label}: failed to spawn: {e}"))?;
    if !status.success() {
        return Err(format!("{label}: exited with {status}"));
    }
    Ok(())
}

pub fn verify_git_commit(repo: &Path, expected_commit: &str) -> Result<(), String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .map_err(|e| format!("git rev-parse {}: {e}", repo.display()))?;
    if !output.status.success() {
        return Err(format!("git rev-parse failed for {}", repo.display()));
    }
    let actual = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if actual != expected_commit {
        return Err(format!(
            "{} commit mismatch: expected {expected_commit}, got {actual}",
            repo.display()
        ));
    }
    Ok(())
}

pub fn export_git_snapshot(repo: &Path, commit: &str, destination: &Path) -> Result<(), String> {
    if repo == destination {
        return Err("staging directory must differ from source cache".into());
    }
    verify_git_commit(repo, commit)?;
    fs::create_dir_all(destination)
        .map_err(|e| format!("mkdir {}: {e}", destination.display()))?;
    let archive = destination.with_extension("tar");
    run_checked(
        Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(["archive", "--format=tar", commit, "-o"])
            .arg(&archive),
        "git archive",
    )?;
    let extract_res = run_checked(
        Command::new("tar")
            .arg("xf")
            .arg(&archive)
            .arg("-C")
            .arg(destination),
        "tar xf",
    );
    let _ = fs::remove_file(&archive);
    extract_res
}

pub fn apply_git_patch(staging: &Path, patch: &Path) -> Result<String, String> {
    run_checked(
        Command::new("git")
            .args(["apply", "--check"])
            .arg(patch)
            .current_dir(staging),
        &format!("git apply --check {}", patch.display()),
    )?;
    run_checked(
        Command::new("git")
            .arg("apply")
            .arg(patch)
            .current_dir(staging),
        &format!("git apply {}", patch.display()),
    )?;
    sha256_file_hex(patch)
}

pub fn replace_checked(path: &Path, before: &str, after: &str) -> Result<(), String> {
    let contents = fs::read_to_string(path)
        .map_err(|e| format!("read {}: {e}", path.display()))?;
    if !contents.contains(before) {
        return Err(format!("expected snippet not found in {}", path.display()));
    }
    let updated = contents.replace(before, after);
    fs::write(path, updated).map_err(|e| format!("write {}: {e}", path.display()))
}

pub fn append_text(path: &Path, suffix: &str) -> Result<(), String> {
    let mut contents = fs::read_to_string(path)
        .map_err(|e| format!("read {}: {e}", path.display()))?;
    contents.push_str(suffix);
    fs::write(path, contents).map_err(|e| format!("write {}: {e}", path.display()))
}

pub fn copy_files(src_dir: &Path, dst_dir: &Path, names: &[&str]) -> Result<(), String> {
    fs::create_dir_all(dst_dir).map_err(|e| format!("mkdir {}: {e}", dst_dir.display()))?;
    for name in names {
        let src = src_dir.join(name);
        let dst = dst_dir.join(name);
        fs::copy(&src, &dst)
            .map_err(|e| format!("copy {} -> {}: {e}", src.display(), dst.display()))?;
    }
    Ok(())
}

pub fn stage_base_mesa(paths: &BuildPaths) -> Result<String, String> {
    export_git_snapshot(&paths.mesa_reference, MESA_PINNED_COMMIT, &paths.staging_dir)?;
    let wakeup_patch = paths.opengl_root.join("shared/zink-submit-wakeup.patch");
    let hash = apply_git_patch(&paths.staging_dir, &wakeup_patch)?;
    let provenance = format!(
        "Mesa commit: {MESA_PINNED_COMMIT}\nExisting Lightning Zink patch SHA256: {hash}\n"
    );
    fs::write(paths.staging_dir.join("lightning-opengl-provenance.txt"), &provenance)
        .map_err(|e| format!("write provenance: {e}"))?;
    Ok(provenance)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_parsing_and_checked_text_replacement() {
        assert_eq!(
            BuildProfile::parse("windows-amd64"),
            Some(BuildProfile::Windows { version: WindowsVersion::Win11, is_64bit: true })
        );
        assert_eq!(
            BuildProfile::parse("win10-x86"),
            Some(BuildProfile::Windows { version: WindowsVersion::Win10, is_64bit: false })
        );
        assert_eq!(
            BuildProfile::parse("win7-amd64"),
            Some(BuildProfile::Windows { version: WindowsVersion::Win7, is_64bit: true })
        );
        assert_eq!(BuildProfile::parse("reactos-i386"), Some(BuildProfile::ReactosI386));
        assert_eq!(BuildProfile::parse("invalid"), None);
        assert_eq!(
            BuildProfile::Windows { version: WindowsVersion::Win10, is_64bit: false }.cross_file(),
            "mingw-i386.ini"
        );
        assert_eq!(BuildProfile::ReactosAmd64.cross_file(), "mingw-amd64.ini");

        let tmp = std::env::temp_dir().join(format!("ql-builder-test-{}.txt", std::process::id()));
        fs::write(&tmp, "alpha beta gamma").unwrap();
        replace_checked(&tmp, "beta", "DELTA").unwrap();
        assert_eq!(fs::read_to_string(&tmp).unwrap(), "alpha DELTA gamma");
        assert!(replace_checked(&tmp, "missing", "x").is_err());
        append_text(&tmp, "\nend").unwrap();
        assert_eq!(fs::read_to_string(&tmp).unwrap(), "alpha DELTA gamma\nend");
        let _ = fs::remove_file(&tmp);
    }
}
