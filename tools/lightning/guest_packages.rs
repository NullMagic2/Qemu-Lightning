//! Module: lightning.tools.guest_packages
//! Purpose: Build and publish pure-Rust guest package planner and setup backends.
//! Created: 2026-10-25
//! Architecture: Both the host media planner and the native `i386`/`amd64` guest setup
//! executables are built from the unified `lightning/guest-packages` Rust crate.
use crate::{
    build::{checked, publish},
    layout::Layout,
};
use std::{env, fs, io, process::Command};

pub fn build(layout: &Layout) -> io::Result<()> {
    layout.prepare()?;
    let source = layout.source.join("lightning/guest-packages");
    let output = layout.scratch.join("guest-packages");
    fs::create_dir_all(&output)?;
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());

    let signer = crate::pe_sign::CodeSigner::load_or_create(layout)?;

    for (arch, rust_target, windres, pe_flags) in [
        (
            "i386",
            "i686-pc-windows-gnu",
            "i686-w64-mingw32-windres",
            "-Wl,--nxcompat,--dynamicbase,--tsaware",
        ),
        (
            "amd64",
            "x86_64-pc-windows-gnu",
            "x86_64-w64-mingw32-windres",
            "-Wl,--nxcompat,--dynamicbase,--high-entropy-va,--tsaware",
        ),
    ] {
        let resource = output.join(format!("setup-{arch}.obj"));
        checked(
            Command::new(windres)
                .current_dir(source.join("guest"))
                .args(["-i", "setup.rc", "-O", "coff", "-o"])
                .arg(&resource),
        )?;
        let guest_target = output.join(format!("guest-{arch}"));
        checked(
            Command::new(&cargo)
                .env("CARGO_TARGET_DIR", &guest_target)
                .env(
                    "RUSTFLAGS",
                    format!(
                        "-C link-arg={} -C link-arg={pe_flags}",
                        resource.display()
                    ),
                )
                .args([
                    "build",
                    "--offline",
                    "--locked",
                    "--release",
                    "--bin",
                    "guest_package_setup",
                    "--target",
                    rust_target,
                    "--manifest-path",
                ])
                .arg(source.join("Cargo.toml")),
        )?;
        let binary = guest_target.join(format!("{rust_target}/release/guest_package_setup.exe"));
        signer.sign_pe_file(&binary)?;
        publish(
            &binary,
            &layout.binaries.join("share/qemu-lightning"),
            &format!("GuestPackageSetup-{arch}.exe"),
        )?;
    }

    let sources = layout
        .binaries
        .join("share/qemu-lightning/guest-package-source");
    for relative in [
        "COPYING",
        "SCHEMA.txt",
        "Cargo.toml",
        "src/lib.rs",
        "src/main.rs",
        "src/bundle.rs",
        "src/guest_ffi.rs",
        "src/guest_plan.rs",
        "src/guest_recovery.rs",
        "src/guest_setup.rs",
        "src/bin/guest_package_setup.rs",
        "guest/setup.rc",
        "guest/setup.manifest",
        "notices/mingw-w64-copyright.txt",
        "notices/gcc-runtime-copyright.txt",
    ] {
        let destination = sources.join(relative);
        publish(
            &source.join(relative),
            destination.parent().unwrap(),
            destination.file_name().unwrap().to_str().unwrap(),
        )?;
    }

    let host_target = output.join("host");
    checked(
        Command::new(&cargo)
            .env("CARGO_TARGET_DIR", &host_target)
            .args([
                "build",
                "--locked",
                "--release",
                "--bin",
                "lightning-guest-packages",
                "--manifest-path",
            ])
            .arg(source.join("Cargo.toml")),
    )?;
    publish(
        &host_target.join("release/lightning-guest-packages"),
        &layout.binaries.join("bin"),
        "lightning-guest-packages",
    )?;
    let registry = layout.binaries.join("share/qemu-lightning/guest-packages");
    fs::create_dir_all(&registry)?;
    if !registry.join("catalog.json").exists() {
        fs::write(
            registry.join("catalog.json"),
            "{\"schema\":1,\"packages\":[]}\n",
        )?;
    }
    Ok(())
}
