//! Module: lightning.tools.gui
//! Purpose: Build and publish the GTK manager and optional Windows transfer helper.
//! Created: 2026-10-08
//! Architecture: Uses the common build lock and publishes only successful builds.
use crate::{
    build::{checked, publish},
    layout::Layout,
};
use std::{env, fs, io, path::{Path, PathBuf}, process::Command};

fn copy_tree(source: &Path, destination: &Path) -> io::Result<()> {
    for entry in fs::read_dir(source)? {
        let entry = entry?;

        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &destination.join(entry.file_name()))?;
        } else if entry.file_type()?.is_file() {
            publish(
                &entry.path(),
                destination,
                &entry.file_name().to_string_lossy(),
            )?;
        }
    }
    Ok(())
}

pub fn run(layout: &Layout, jobs: usize) -> io::Result<()> {
    layout.prepare()?;
    let library = layout.binaries.join("lib/lightning");
    let flags = format!(
        "-L\x1fnative={}\x1f-C\x1flink-arg=-Wl,--disable-new-dtags,-rpath,$ORIGIN/../lib/lightning",
        library.display()
    );
    let mut cargo = Command::new("cargo");
    cargo
        .env("CARGO_TARGET_DIR", layout.scratch.join("manager"))
        .env("CARGO_ENCODED_RUSTFLAGS", flags)
        .env("LD_LIBRARY_PATH", &library)
        .args(["build", "--locked", "--release", "--manifest-path"])
        .arg(layout.source.join("lightning/manager/Cargo.toml"))
        .args(["-j", &jobs.to_string()]);
    checked(&mut cargo)?;
    publish(
        &layout
            .scratch
            .join("manager/release/qemu-lightning-manager"),
        &layout.binaries.join("bin"),
        "qemu-lightning-manager",
    )?;
    let assets = layout.source.join("lightning/manager/assets");
    copy_tree(&assets.join("icons"), &layout.binaries.join("share/icons"))?;
    for name in [
        "YARU-COPYRIGHT",
        "YARU-PROVENANCE.txt",
        "GTK-VNC-COPYRIGHT",
        "FLUENT-LICENSE",
        "FLUENT-PROVENANCE.txt",
    ] {
        publish(
            &assets.join(name),
            &layout.binaries.join("share/licenses/qemu-lightning"),
            name,
        )?;
    }
    let launcher = layout.scratch.join("org.qemulightning.Manager.desktop");
    let binary = layout.binaries.join("bin/qemu-lightning-manager");
    let escaped = binary
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('`', "\\`")
        .replace('$', "\\$")
        .replace('%', "%%");
    fs::write(&launcher, format!("[Desktop Entry]\nType=Application\nName=Qemu-Lightning\nComment=Manage virtual machines\nExec=\"{escaped}\"\nIcon=org.qemulightning.Manager\nStartupWMClass=Qemu-lightning-manager\nTerminal=false\nCategories=System;Emulator;\nKeywords=qemu-lightning;Qemu Lightning;Virtual Machine;VM;\n"))?;
    publish(
        &launcher,
        &layout.binaries.join("share/applications"),
        "org.qemulightning.Manager.desktop",
    )?;
    println!("Qemu manager published to {}", binary.display());
    Ok(())
}

fn windows_rustc() -> Command {
    let mut command = Command::new(env::var_os("RUSTC_WINDOWS").unwrap_or_else(|| "rustc".into()));
    command.args([
        "--edition=2021",
        "--target=x86_64-pc-windows-gnu",
        "-Copt-level=2",
    ]);
    if let Some(sysroot) = env::var_os("WINDOWS_SYSROOT") {
        command.arg("--sysroot").arg(sysroot);
    }
    if let Some(linker) = env::var_os("WINDOWS_LINKER") {
        command
            .arg("-C")
            .arg(format!("linker={}", linker.to_string_lossy()));
    }
    command
}

fn windows_windres() -> Command {
    Command::new(
        env::var_os("WINDOWS_WINDRES").unwrap_or_else(|| "x86_64-w64-mingw32-windres".into()),
    )
}

fn compile_resource(layout: &Layout, rc_name: &str, object_name: &str) -> io::Result<PathBuf> {
    let resources = layout.source.join("lightning/transfers/resources");
    let output = layout.scratch.join(object_name);
    checked(
        windows_windres()
            .current_dir(&resources)
            .args(["-i", rc_name, "-O", "coff", "-o"])
            .arg(&output),
    )?;
    Ok(output)
}

fn build_windows_exe(
    layout: &Layout,
    source: &str,
    rc_name: &str,
    object_name: &str,
    exe_name: &str,
) -> io::Result<()> {
    let resource = compile_resource(layout, rc_name, object_name)?;
    let output = layout.scratch.join(exe_name);
    let mut command = windows_rustc();
    checked(
        command
            .arg("-C")
            .arg(format!("link-arg={}", resource.display()))
            .arg("-C")
            .arg("link-arg=-Wl,--nxcompat,--dynamicbase,--high-entropy-va,--tsaware")
            .arg(layout.source.join(source))
            .arg("-o")
            .arg(&output),
    )?;
    publish(
        &output,
        &layout.binaries.join("share/qemu-lightning"),
        exe_name,
    )
}

pub fn guest(layout: &Layout) -> io::Result<()> {
    layout.prepare()?;
    build_windows_exe(
        layout,
        "lightning/transfers/src/guest.rs",
        "transfers.rc",
        "qemu_transfers_res.o",
        "QemuTransfers.exe",
    )?;
    build_windows_exe(
        layout,
        "lightning/transfers/src/setup_main.rs",
        "setup.rc",
        "qemu_guest_setup_res.o",
        "QemuGuestSetup.exe",
    )?;
    println!(
        "Windows helpers built. Execution in a real Windows guest must be verified separately."
    );
    Ok(())
}
