//! Module: lightning.direct3d_bridge.legacy_launcher
//! Purpose: Launch a 32-bit Direct3D 8/9 application with the private Lightning runtime.
//! Created: 2026-10-25
//! Architecture: Reuses shared PE32 validation and Win32 FFI from `lightning_direct3d_bridge`.
#![cfg_attr(all(windows, lightning_gui), windows_subsystem = "windows")]

#[cfg(windows)]
use std::process::Command;
use std::{
    env, fs, io,
    path::PathBuf,
    process::ExitCode,
};

use lightning_direct3d_bridge::{
    packaging::fail,
    pixel_verify::check_pe32,
    win_ffi::{sys, to_wide},
};

fn run() -> io::Result<i32> {
    let mut args = env::args_os().skip(1);
    let first = args.next().ok_or_else(|| {
        fail("Usage: QemuLightningLegacy.exe [--compat-xp] <32-bit application.exe> [arguments...]")
    })?;
    let compat_xp = first == "--compat-xp";
    let target = PathBuf::from(if compat_xp {
        args.next()
            .ok_or_else(|| fail("--compat-xp requires an application path"))?
    } else {
        first
    })
    .canonicalize()?;

    #[cfg(windows)]
    let target = {
        let text = target.as_os_str().to_string_lossy();
        if let Some(tail) = text.strip_prefix("\\\\?\\UNC\\") {
            PathBuf::from(format!("\\\\{tail}"))
        } else if let Some(tail) = text.strip_prefix("\\\\?\\") {
            PathBuf::from(tail)
        } else {
            target
        }
    };

    check_pe32(&target)?;
    let root = env::current_exe()?
        .parent()
        .ok_or_else(|| fail("Launcher directory missing"))?
        .to_owned();
    let runtime = root.join("x86");
    for file in [
        "d3d8.dll",
        "d3d9.dll",
        "vulkan-1.dll",
        "QemuLightningVulkan.dll",
        "QemuLightningD3D10.dll",
    ] {
        check_pe32(&runtime.join(file))?;
    }
    let manifest = runtime.join("QemuLightningVulkan.json");
    if !manifest.is_file() {
        return Err(fail("Missing private Vulkan ICD manifest"));
    }
    let logs = root.join("logs");
    fs::create_dir_all(&logs)?;

    #[cfg(windows)]
    {
        let path = to_wide(&runtime.to_string_lossy());
        if unsafe { sys::SetDllDirectoryW(path.as_ptr()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut command = Command::new(&target);
        command
            .args(args)
            .current_dir(target.parent().unwrap())
            .env("VK_DRIVER_FILES", &manifest)
            .env("VK_ICD_FILENAMES", &manifest)
            .env("DXVK_LOG_PATH", &logs)
            .env("VK_LOADER_DEBUG", "error,warn")
            .env("MESA_SHADER_CACHE_DIR", root.join("shader-cache"));
        if compat_xp {
            command.env("__COMPAT_LAYER", "WINXPSP3");
        }
        let mut child = command.spawn()?;
        let launch_note = format!(
            "Application: {}\nPID: {}\nCompatibility: {}\nRuntime: {}\n",
            target.display(),
            child.id(),
            if compat_xp {
                "WINXPSP3 (child only)"
            } else {
                "inherited"
            },
            runtime.display()
        );
        let _ = fs::write(
            logs.join(format!("launcher-{}.log", std::process::id())),
            launch_note,
        );
        #[cfg(not(lightning_gui))]
        println!(
            "Lightning legacy runtime: {}\nApplication: {}\nPID: {}\nLogs: {}",
            runtime.display(),
            target.display(),
            child.id(),
            logs.display()
        );
        Ok(child.wait()?.code().unwrap_or(1))
    }

    #[cfg(not(windows))]
    {
        let _ = (sys::SetDllDirectoryW, to_wide);
        Err(fail("This launcher runs in the Windows guest"))
    }
}

fn legacy_exit_status(code: i32) -> u8 {
    if code == 0 {
        0
    } else {
        code.clamp(1, i32::from(u8::MAX)) as u8
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(legacy_exit_status(code)),
        Err(error) => {
            #[cfg(not(all(windows, lightning_gui)))]
            eprintln!("Qemu-Lightning legacy launch failed: {error}");
            #[cfg(all(windows, lightning_gui))]
            {
                const ERROR_DIALOG_FLAGS: u32 = 0x10;
                let text = to_wide(&format!(
                    "Qemu-Lightning could not open this application.\n\n{error}"
                ));
                let title = to_wide("Qemu-Lightning");
                unsafe {
                    sys::MessageBoxW(
                        core::ptr::null_mut(),
                        text.as_ptr(),
                        title.as_ptr(),
                        ERROR_DIALOG_FLAGS,
                    );
                }
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::legacy_exit_status;

    #[test]
    fn windows_exception_status_never_reports_success() {
        assert_eq!(legacy_exit_status(0), 0);
        assert_eq!(legacy_exit_status(7), 7);
        assert_eq!(legacy_exit_status(256), u8::MAX);
        assert_eq!(legacy_exit_status(0xc000_0005u32 as i32), 1);
    }
}
