//! Module: lightning.direct3d12_umd.build
//! Purpose: Build the production Windows D3D12 UMD DLL and public-device probe.
//! Created: 2026-10-24 (simplified 2026-12-25)
//! Architecture: Rust orchestrates official WDK/Vulkan header compilation only.
//! All outputs are explicit and private; no publication, installation or VM work.
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const KIT_VERSION: &str = "10.0.28000.0";
const WINDOWS_TARGET: &str = "x86_64-pc-windows-gnu";

fn checked(command: &mut Command) -> io::Result<()> {
    let status = command.status()?;
    if !status.success() {
        return Err(io::Error::other(format!("{command:?} failed: {status}")));
    }
    Ok(())
}

fn captured(command: &mut Command) -> io::Result<Output> {
    let output = command.output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "{command:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(output)
}

fn file_digest(path: &Path) -> io::Result<String> {
    let output = captured(Command::new("sha256sum").arg("--").arg(path))?;
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .next()
        .map(str::to_owned)
        .ok_or_else(|| io::Error::other("missing cache build digest"))
}

fn pipeline_build_id(source: &Path, output: &Path) -> io::Result<String> {
    let mut paths = Vec::new();
    for dir in [source.to_path_buf(), source.join("src")] {
        if dir.is_dir() {
            for entry in fs::read_dir(dir)? {
                paths.push(entry?.path());
            }
        }
    }
    paths.sort();
    let mut inputs = String::new();
    for path in paths {
        let name = path.file_name().unwrap().to_string_lossy();
        let extension = path.extension().and_then(|s| s.to_str());
        if path.is_file()
            && !name.starts_with("generate_")
            && name != "emit_headers.rs"
            && matches!(extension, Some("rs" | "c" | "h" | "inc"))
        {
            let label = path.strip_prefix(source).unwrap_or(&path);
            inputs.push_str(&format!("{}  {}\n", file_digest(&path)?, label.display()));
        }
    }
    for name in [
        "../graphics-driver/native_history.h",
        "../contracts/src/lib.rs",
        "../contracts/src/adapter.rs",
        "../contracts/src/allocation.rs",
        "../contracts/src/memory.rs",
    ] {
        inputs.push_str(&format!("{}  {}\n", file_digest(&source.join(name))?, name));
    }
    if let Some(dependency) = env::var_os("DX12_SHADER_DEPENDENCY") {
        inputs.push_str(&format!(
            "{}  paired-native-shader-compiler\n",
            file_digest(Path::new(&dependency))?
        ));
    }
    let manifest = output.join("native-pipeline-build-inputs.sha256");
    fs::write(&manifest, inputs)?;
    let digest = file_digest(&manifest)?;
    fs::write(
        output.join("native-pipeline-build-id.txt"),
        format!("{digest}\n"),
    )?;
    Ok(digest)
}

fn required_path(variable: &str) -> io::Result<PathBuf> {
    PathBuf::from(
        env::var_os(variable).ok_or_else(|| io::Error::other(format!("missing {variable}")))?,
    )
    .canonicalize()
}

fn verify_headers(include: &Path) -> io::Result<()> {
    for line in include_str!("../../vulkan-headers.sha256").lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let (expected, relative) = line
            .split_once("  ")
            .ok_or_else(|| io::Error::other("invalid header pin"))?;
        let output = captured(
            Command::new("sha256sum")
                .arg("--")
                .arg(include.join(relative)),
        )?;
        let actual = String::from_utf8_lossy(&output.stdout);
        if actual.split_whitespace().next() != Some(expected) {
            return Err(io::Error::other(format!(
                "pinned Vulkan header mismatch: {relative}"
            )));
        }
    }
    println!("Verified local Vulkan-Headers v1.4.335 dependency hashes");
    Ok(())
}

fn compile(
    kit: &Path,
    include: &Path,
    source: &Path,
    object: &Path,
    generated: &Path,
) -> io::Result<()> {
    let mut command = Command::new(kit.join("llvm/usr/bin/clang-cl-21"));
    command
        .args([
            "/nologo",
            "/c",
            "/TC",
            "/std:c11",
            "/O2",
            "/Oi",
            "/GS-",
            "/W4",
            "/WX",
            "/D_WIN64",
            "/DWINVER=0x0A00",
            "/D_WIN32_WINNT=0x0A00",
            "/DD3D_UMD_INTERFACE_VERSION=D3D_UMD_INTERFACE_VERSION_WDDM2_0",
            "/DD3D12DDI_MINOR_HEADER_VERSION=3",
            "-Xclang",
            "-ivfsoverlay",
            "-Xclang",
        ])
        .arg(kit.join("case-insensitive-headers.json"))
        .arg(format!("/I{}", generated.display()))
        .arg(format!("/I{}", include.display()));
    for (tree, section) in [
        ("wdk/c/Include", "um"),
        ("wdk/c/Include", "shared"),
        ("sdk/c/Include", "um"),
        ("sdk/c/Include", "shared"),
        ("wdk/c/Include", "km/crt"),
        ("sdk/c/Include", "ucrt"),
    ] {
        command.arg(format!(
            "/imsvc{}",
            kit.join(tree).join(KIT_VERSION).join(section).display()
        ));
    }
    // Official d3d10umddi.h defines legacy numeric globals for C under this
    // guard. adapter_abi.c owns them; other WDK TUs need only the types.
    if source.file_name().is_some_and(|name| {
        matches!(
            name.to_str(),
            Some(
                "native_fences_abi.c"
                    | "native_present_abi.c"
                    | "native_objects_abi.c"
                    | "native_dispatch_abi.c"
                    | "native_wddm.c"
                    | "native_wddm_resources.c"
                    | "native_submit.c"
                    | "native_resources_abi.c"
                    | "native_shaders_abi.c"
                    | "native_commands_abi.c"
                    | "native_pipelines_abi.c"
                    | "native_queries_abi.c"
                    | "native_signatures_abi.c"
                    | "native_fixed_states_abi.c"
                    | "native_images_abi.c"
                    | "native_descriptors_abi.c"
            )
        )
    }) {
        command.args(["/D_D3D10_CONSTANTS", "/D_D3D10_1_CONSTANTS"]);
    }
    checked(command.arg(format!("/Fo{}", object.display())).arg(source))
}

fn link_dll(kit: &Path, output: &Path, objects: &[PathBuf], memory: &Path) -> io::Result<()> {
    checked(
        Command::new(kit.join("llvm/usr/bin/lld-link-21"))
            .args([
                "/nologo",
                "/nodefaultlib",
                "/machine:x64",
                "/opt:ref",
                "/dll",
                "/noentry",
            ])
            .arg(format!("/out:{}", output.display()))
            .args(objects)
            .arg(memory)
            .arg(kit.join("sdk/c/um/x64/kernel32.Lib"))
            .arg(kit.join("sdk/c/um/x64/User32.Lib")),
    )
}

fn main() -> io::Result<()> {
    let source = PathBuf::from(
        env::args_os()
            .nth(1)
            .ok_or_else(|| io::Error::other("usage: build-native-umd SOURCE_DIR OUTPUT_DIR"))?,
    )
    .canonicalize()?;
    let output = PathBuf::from(
        env::args_os()
            .nth(2)
            .ok_or_else(|| io::Error::other("missing private output directory"))?,
    );
    fs::create_dir_all(&output)?;
    let output = output.canonicalize()?;
    let kit = required_path("WDDM_TOOLCHAIN")?;
    let headers = required_path("VULKAN_HEADERS_INCLUDE")?;
    let graphics_root = env::var_os("GRAPHICS_SOURCE_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| source.parent().unwrap().parent().unwrap().to_path_buf())
        .canonicalize()?;
    let host_rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let windows_rustc = env::var_os("RUSTC_WINDOWS").unwrap_or_else(|| "rustc".into());

    verify_headers(&headers)?;
    let contracts_src = graphics_root.join("lightning/contracts/src/lib.rs");
    let host_contracts = output.join("liblightning_contracts_host.rlib");
    checked(
        Command::new(&host_rustc)
            .args(["--edition=2024", "-Dwarnings", "--crate-type=rlib"])
            .arg(&contracts_src)
            .arg("-o")
            .arg(&host_contracts),
    )?;
    let win_contracts = output.join("liblightning_contracts_win.rlib");
    checked(
        Command::new(&windows_rustc)
            .args([
                "--edition=2024",
                "--target",
                WINDOWS_TARGET,
                "--crate-type=rlib",
                "-Cpanic=abort",
                "-Copt-level=2",
                "-Dwarnings",
                "-o",
            ])
            .arg(&win_contracts)
            .arg(&contracts_src),
    )?;
    let host_extern = format!("lightning_contracts={}", host_contracts.display());
    let win_extern = format!("lightning_contracts={}", win_contracts.display());

    // Emit graphics_adapter.h and all 19 D3D12 contract headers in one pass.
    let host_umd = output.join("liblightning_direct3d12_umd.rlib");
    checked(
        Command::new(&host_rustc)
            .args([
                "--edition=2024",
                "-Dwarnings",
                "--crate-type=rlib",
                "--crate-name=lightning_direct3d12_umd",
                "--cfg",
                "feature=\"std\"",
            ])
            .arg(source.join("src/lib.rs"))
            .arg("--extern")
            .arg(&host_extern)
            .arg("-o")
            .arg(&host_umd),
    )?;
    let dx12_emitter = output.join("emit-dx12-headers");
    checked(
        Command::new(&host_rustc)
            .args(["--edition=2024", "-Dwarnings"])
            .arg(source.join("src/bin/emit_headers.rs"))
            .arg("--extern")
            .arg(&host_extern)
            .arg("--extern")
            .arg(format!("lightning_direct3d12_umd={}", host_umd.display()))
            .arg("-o")
            .arg(&dx12_emitter),
    )?;
    checked(Command::new(&dx12_emitter).arg(&output))?;

    // Emit the KMD allocation descriptor header via the graphics-driver emitter.
    let host_driver = output.join("liblightning_graphics_driver_host.rlib");
    checked(
        Command::new(&host_rustc)
            .args([
                "--edition=2021",
                "-Dwarnings",
                "--crate-type=rlib",
                "--crate-name=lightning_graphics_driver",
                "--cfg",
                "feature=\"std\"",
            ])
            .arg(graphics_root.join("lightning/graphics-driver/src/lib.rs"))
            .arg("--extern")
            .arg(&host_extern)
            .arg("-o")
            .arg(&host_driver),
    )?;
    let driver_emitter = output.join("emit-driver-headers");
    checked(
        Command::new(&host_rustc)
            .args(["--edition=2021", "-Dwarnings"])
            .arg(format!("-Ldependency={}", output.display()))
            .arg(graphics_root.join("lightning/graphics-driver/src/bin/emit_headers.rs"))
            .arg("--extern")
            .arg(&host_extern)
            .arg("--extern")
            .arg(format!("lightning_graphics_driver={}", host_driver.display()))
            .arg("-o")
            .arg(&driver_emitter),
    )?;
    checked(
        Command::new(&driver_emitter)
            .arg("policy")
            .arg(output.join("graphics_policy.h")),
    )?;

    fs::create_dir_all(output.join("objects"))?;
    fs::create_dir_all(output.join("production"))?;
    let object = |name: &str| output.join("objects").join(format!("{name}.obj"));
    let library = output.join("adapter.lib");
    let pipeline_id = pipeline_build_id(&source, &output)?;
    checked(
        Command::new(&windows_rustc)
            .env("QLDX12_PIPELINE_BUILD_ID", &pipeline_id)
            .args([
                "--edition=2024",
                "--target",
                WINDOWS_TARGET,
                "--crate-type=staticlib",
                "-Cpanic=abort",
                "-Copt-level=2",
                "-Dwarnings",
                "-o",
            ])
            .arg(&library)
            .arg("--extern")
            .arg(&win_extern)
            .arg(source.join("src/adapter_staticlib.rs")),
    )?;
    checked(
        Command::new(&windows_rustc)
            .args([
                "--edition=2024",
                "--target",
                WINDOWS_TARGET,
                "--crate-type=lib",
                "--emit=obj",
                "-Cpanic=abort",
                "-Copt-level=2",
                "-Dwarnings",
                "-o",
            ])
            .arg(object("freestanding_memory"))
            .arg(source.join("src/freestanding_memory.rs")),
    )?;
    checked(
        Command::new(&windows_rustc)
            .args([
                "--edition=2024",
                "--target",
                WINDOWS_TARGET,
                "-Copt-level=2",
                "-Dwarnings",
                "-o",
            ])
            .arg(output.join("production/QemuLightningD3D12Probe.exe"))
            .arg(source.join("src/bin/public_device_probe.rs")),
    )?;
    checked(
        Command::new(&windows_rustc)
            .args([
                "--edition=2024",
                "--target",
                WINDOWS_TARGET,
                "-Copt-level=2",
                "-Dwarnings",
                "-o",
            ])
            .arg(output.join("production/QemuLightningD3D12Qual.exe"))
            .arg(source.join("src/bin/live_qualification.rs")),
    )?;

    let c_modules = [
        "adapter_abi",
        "native_dispatch_abi",
        "native_wddm",
        "native_wddm_resources",
        "native_submit",
        "native_fences_abi",
        "fence_os",
        "backend_platform",
        "backend_present",
        "native_present_abi",
        "backend_queue",
        "backend_buffer",
        "native_shaders_abi",
        "native_commands_abi",
        "native_pipelines_abi",
        "native_queries_abi",
        "native_signatures_abi",
        "native_fixed_states_abi",
        "backend_graphics",
        "backend_blit",
        "backend_native_shader",
        "native_objects_abi",
        "native_resources_abi",
        "native_descriptors_abi",
        "native_images_abi",
        "backend_image",
    ];
    for name in c_modules {
        compile(
            &kit,
            &headers,
            &source.join(format!("{name}.c")),
            &object(name),
            &output,
        )?;
    }
    let mut production_objects: Vec<PathBuf> = c_modules.iter().map(|n| object(n)).collect();
    production_objects.push(library);
    link_dll(
        &kit,
        &output.join("production/QemuLightningD3D12Bootstrap.dll"),
        &production_objects,
        &object("freestanding_memory"),
    )?;
    if let Some(path) = env::var_os("DX12_SHADER_DEPENDENCY") {
        fs::copy(
            PathBuf::from(path).canonicalize()?,
            output.join("production/QemuLightningShader.dll"),
        )?;
    }
    println!(
        "Native D3D12 production driver and public-device probe built at {}",
        output.display()
    );
    Ok(())
}
