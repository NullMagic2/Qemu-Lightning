//! Module: lightning.tools.venus_host
//! Purpose: Build the genuine isolated Venus host from an explicit matching renderer bundle.
//! Created: 2026-10-09
//! Architecture: Uses the shared build lock, relative runtime lookup and preserved upstream source/license.
use crate::{
    build::{checked, publish},
    layout::{reject_symlink, Layout},
};
use std::{
    env, fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};
fn rustc() -> Command {
    Command::new(env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
}
fn regular(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;

    if !metadata.is_file() || metadata.len() == 0 {
        return Err(io::Error::other(format!(
            "Expected nonempty regular artifact {}",
            path.display()
        )));
    }
    Ok(())
}
pub fn build(layout: &Layout) -> io::Result<()> {
    let bundle = match env::var_os("LIGHTNING_VIRGL_BUNDLE") {
        Some(path) => PathBuf::from(path),
        None => crate::paired_virgl::build(layout)?,
    };

    for name in [
        "libvirglrenderer.so.1",
        "virgl_render_server",
        "COPYING",
        "virglrenderer-source.tar.xz",
        "provenance.json",
        "virgl/virglrenderer.h",
        "virgl/virgl-version.h",
    ] {
        regular(&bundle.join(name))?;
    }
    layout.prepare()?;
    let output = layout.scratch.join("venus-host");
    reject_symlink(&output)?;
    fs::create_dir_all(&output)?;
    let source = layout.source.join("lightning/guest-vulkan");

    let contracts = output.join("liblightning_contracts.rlib");
    checked(
        rustc()
            .args(["--edition=2024", "-Dwarnings", "--crate-type=rlib"])
            .arg(layout.source.join("lightning/contracts/src/lib.rs"))
            .arg("-o")
            .arg(&contracts),
    )?;
    let contracts_extern = format!("lightning_contracts={}", contracts.display());
    // Pure-Rust library without libvirglrenderer link symbols for mock ABI fixtures.
    let library = output.join("liblightning_guest_vulkan.rlib");
    checked(
        rustc()
            .args([
                "--edition=2021",
                "-Dwarnings",
                "--crate-type=rlib",
                "--crate-name=lightning_guest_vulkan",
                "--cfg",
                "feature=\"std\"",
            ])
            .arg(source.join("src/lib.rs"))
            .arg("--extern")
            .arg(&contracts_extern)
            .arg("-o")
            .arg(&library),
    )?;
    // Pure-Rust library with libvirglrenderer ABI bindings enabled (replaces venus_abi.c & venus_ipc.c).
    let virgl_library = output.join("liblightning_guest_vulkan_virgl.rlib");
    checked(
        rustc()
            .args([
                "--edition=2021",
                "-Dwarnings",
                "--crate-type=rlib",
                "--crate-name=lightning_guest_vulkan",
                "--cfg",
                "feature=\"std\"",
                "--cfg",
                "feature=\"virgl-abi\"",
                "-Copt-level=2",
            ])
            .arg(source.join("src/lib.rs"))
            .arg("--extern")
            .arg(&contracts_extern)
            .arg("-o")
            .arg(&virgl_library),
    )?;
    // Verify framing, stale generations, POSIX IPC and bounded aperture ownership before
    // publishing a worker. These deterministic tests initialize no GPU or VM.
    let tests = output.join("venus-service-tests");
    checked(
        rustc()
            .args([
                "--edition=2021",
                "-Dwarnings",
                "--test",
                "--crate-name=lightning_guest_vulkan",
                "--cfg",
                "feature=\"std\"",
                "--cfg",
                "feature=\"virgl-abi\"",
            ])
            .arg(source.join("src/lib.rs"))
            .arg("--extern")
            .arg(&contracts_extern)
            .arg("-C")
            .arg(format!("link-arg=-L{}", bundle.display()))
            .arg("-C")
            .arg("link-arg=-l:libvirglrenderer.so.1")
            .arg("-C")
            .arg(format!("link-arg=-Wl,-rpath,{}", bundle.display()))
            .arg("-o")
            .arg(&tests),
    )?;
    checked(&mut Command::new(tests))?;
    // Exercise the production lost-context counter path through explicit
    // renderer ABI models. No renderer or physical GPU starts in this check.
    let retirement = output.join("host-retirement-abi");
    checked(
        rustc()
            .args(["--edition=2021", "-Dwarnings", "-Copt-level=2", "-Cpanic=abort"])
            .arg(source.join("src/bin/host_retirement_abi.rs"))
            .arg("-L")
            .arg(format!("dependency={}", output.display()))
            .arg("--extern")
            .arg(&contracts_extern)
            .arg("--extern")
            .arg(format!("lightning_guest_vulkan={}", library.display()))
            .arg("-o")
            .arg(&retirement),
    )?;
    checked(&mut Command::new(retirement))?;
    let binary = output.join("lightning-venus-host");
    checked(
        rustc()
            .args([
                "--edition=2021",
                "-Dwarnings",
                "-Copt-level=2",
                "--cfg",
                "feature=\"virgl-abi\"",
            ])
            .arg(source.join("src/bin/lightning_venus_host.rs"))
            .arg("-L")
            .arg(format!("dependency={}", output.display()))
            .arg("--extern")
            .arg(&contracts_extern)
            .arg("--extern")
            .arg(format!("lightning_guest_vulkan={}", virgl_library.display()))
            .arg("-C")
            .arg(format!("link-arg=-L{}", bundle.display()))
            .arg("-C")
            .arg("link-arg=-l:libvirglrenderer.so.1")
            .arg("-C")
            .arg("link-arg=-Wl,-rpath,$ORIGIN/../lib/lightning-venus")
            .arg("-o")
            .arg(&binary),
    )?;
    let runtime = layout.binaries.join("lib/lightning-venus");
    publish(
        &bundle.join("libvirglrenderer.so.1"),
        &runtime,
        "libvirglrenderer.so.1",
    )?;
    // ZIP extraction and copy-only dependency staging can lose execute bits.
    // Repair an owned staging copy before atomic publication, never the input.
    let render_server = output.join("virgl_render_server");
    fs::copy(bundle.join("virgl_render_server"), &render_server)?;
    fs::set_permissions(&render_server, fs::Permissions::from_mode(0o755))?;
    publish(
        &render_server,
        &layout.binaries.join("tools"),
        "virgl_render_server",
    )?;
    let docs = layout.binaries.join("share/lightning/venus-host");

    for name in ["COPYING", "virglrenderer-source.tar.xz", "provenance.json"] {
        publish(&bundle.join(name), &docs, name)?;
    }
    publish(
        &source.join("virgl-host-memory-properties.patch"),
        &docs,
        "virgl-host-memory-properties.patch",
    )?;
    publish(
        &source.join("virgl-host-device-binding.patch"),
        &docs,
        "virgl-host-device-binding.patch",
    )?;
    publish(
        &source.join("virgl-host-c11-threads.patch"),
        &docs,
        "virgl-host-c11-threads.patch",
    )?;
    publish(
        &source.join("virgl-host-shared-import.patch"),
        &docs,
        "virgl-host-shared-import.patch",
    )?;
    publish(
        &binary,
        &layout.binaries.join("bin"),
        "lightning-venus-host",
    )?;
    println!("Built genuine Venus host worker with relative library lookup. Native Windows adapter/ICD acceptance remains separate.");
    Ok(())
}
