//! Module: lightning.direct3d_bridge.build_fixture
//! Purpose: Build the pure-Rust `LightningD3dBridgeSmoke.exe` beside staged DXVK DLLs.
//! Created: 2026-10-09
//! Architecture: Validates pinned DXVK requirements in Rust (`dxvk_requirements.rs`) and
//! builds `native_smoke` via `cargo build --target x86_64-pc-windows-gnu` (no C++ / clang-cl).

use std::{env, fs, io, path::Path, process::Command};

use lightning_direct3d_bridge::{
    packaging::{copy_file, fail},
    requirements::{emit_rust_module, extract_from_git_checkout},
};

fn checked(command: &mut Command, log: &Path) -> io::Result<Vec<u8>> {
    let output = command.output()?;
    let mut diagnostic = output.stdout.clone();
    diagnostic.extend_from_slice(&output.stderr);
    fs::write(log, diagnostic)?;
    if !output.status.success() {
        return Err(fail(format!("Build failed; inspect {}", log.display())));
    }
    Ok(output.stdout)
}

fn main() -> io::Result<()> {
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    if arguments.len() != 3 && arguments.len() != 4 {
        return Err(fail(
            "Usage: build_fixture WORKSPACE PINNED_DXVK_SOURCE STAGED_BUNDLE [TARGET_TRIPLE]",
        ));
    }
    let workspace = fs::canonicalize(&arguments[0])?;
    let upstream = fs::canonicalize(&arguments[1])?;
    let bundle = fs::canonicalize(&arguments[2])?;
    let target = arguments
        .get(3)
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "x86_64-pc-windows-gnu".to_owned());

    for file in [bundle.join("dxgi.dll"), bundle.join("d3d11.dll")] {
        if !file.is_file() {
            return Err(fail(format!("Required staged input missing: {}", file.display())));
        }
    }

    let spec = extract_from_git_checkout(&upstream)?;
    fs::write(bundle.join("dxvk_requirements.rs"), emit_rust_module(&spec))?;

    let target_dir = bundle.join("rust-target");
    checked(
        Command::new("cargo")
            .current_dir(&workspace)
            .args([
                "build",
                "--release",
                "--offline",
                "-p",
                "lightning-direct3d-bridge",
                "--bin",
                "native_smoke",
                "--target",
                &target,
            ])
            .env("CARGO_TARGET_DIR", &target_dir),
        &bundle.join("native-smoke-compile.log"),
    )?;

    let built = target_dir.join(&target).join("release/native_smoke.exe");
    let executable = bundle.join("LightningD3dBridgeSmoke.exe");
    copy_file(&built, &executable)?;
    println!("{}", executable.display());
    Ok(())
}
