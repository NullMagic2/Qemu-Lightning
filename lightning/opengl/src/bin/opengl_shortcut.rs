// Module: qemu_lightning.opengl.shortcut
// Purpose: Create a Windows Shell shortcut (.lnk) pointing to the packaged OpenGL launcher or smoke app.
// Created: 2026-12-25
// Architecture: Pure-Rust replacement for shortcut.cpp using direct IShellLinkW/IPersistFile COM vtables.

use lightning_opengl::runtime::{quote_argument, sibling_file, wide_slice_to_string};
use lightning_opengl::win_ffi::{sys, to_wide, *};
use std::ffi::c_void;
use std::process::ExitCode;
use std::ptr::null_mut;

fn usage() -> ExitCode {
    eprintln!("Usage: QemuLightningOpenGLShortcut.exe [--smoke] SHORTCUT.lnk");
    ExitCode::from(2)
}

fn create_shortcut(smoke: bool, shortcut_path: &str) -> Result<(), String> {
    if shortcut_path.is_empty() || !shortcut_path.to_ascii_lowercase().ends_with(".lnk") {
        return Err("Shortcut path must end with .lnk".into());
    }
    let launcher_name = if smoke {
        "framebuffer_guest_smoke.exe"
    } else {
        "QemuLightningOpenGLRun.exe"
    };
    let launcher_w = sibling_file(launcher_name)
        .map_err(|e| format!("failed to locate {launcher_name}: error {e}"))?;
    let launcher_str = wide_slice_to_string(&launcher_w);
    let working_dir = launcher_str
        .rfind('\\')
        .map(|pos| &launcher_str[..pos])
        .ok_or_else(|| "invalid launcher path".to_string())?;

    let arguments_str = if smoke {
        String::new()
    } else {
        let gears_w = sibling_file("wglgears.exe")
            .or_else(|_| sibling_file("wglgears64.exe"))
            .map_err(|e| format!("failed to locate wglgears executable: error {e}"))?;
        format!("--maximize {} -info", quote_argument(&wide_slice_to_string(&gears_w)))
    };

    let hr_init = unsafe { sys::CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED) };
    if hr_init < 0 {
        return Err(format!("CoInitializeEx failed: 0x{:08x}", hr_init as u32));
    }
    let result = (|| -> Result<(), String> {
        let mut link_raw: *mut c_void = null_mut();
        let hr = unsafe {
            sys::CoCreateInstance(
                &CLSID_SHELL_LINK,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_ISHELL_LINK_W,
                &mut link_raw,
            )
        };
        if hr < 0 || link_raw.is_null() {
            return Err(format!("CoCreateInstance(IShellLinkW) failed: 0x{:08x}", hr as u32));
        }
        let link = link_raw as *mut IShellLinkW;
        let save_result = (|| -> Result<(), String> {
            let vtbl = unsafe { &*(*link).lpVtbl };
            let work_w = to_wide(working_dir);
            let args_w = to_wide(&arguments_str);
            let desc_w = to_wide(if smoke {
                "QEMU Lightning Framebuffer Smoke"
            } else {
                "QEMU Lightning OpenGL Gears"
            });
            if unsafe { (vtbl.SetPath)(link, launcher_w.as_ptr()) } < 0
                || unsafe { (vtbl.SetWorkingDirectory)(link, work_w.as_ptr()) } < 0
                || unsafe { (vtbl.SetArguments)(link, args_w.as_ptr()) } < 0
                || unsafe { (vtbl.SetDescription)(link, desc_w.as_ptr()) } < 0
                || unsafe { (vtbl.SetIconLocation)(link, launcher_w.as_ptr(), 0) } < 0
            {
                return Err("IShellLinkW property assignment failed".into());
            }
            let mut persist_raw: *mut c_void = null_mut();
            let qi = unsafe { (vtbl.QueryInterface)(link, &IID_IPERSIST_FILE, &mut persist_raw) };
            if qi < 0 || persist_raw.is_null() {
                return Err(format!("QueryInterface(IPersistFile) failed: 0x{:08x}", qi as u32));
            }
            let persist = persist_raw as *mut IPersistFile;
            let p_vtbl = unsafe { &*(*persist).lpVtbl };
            let shortcut_w = to_wide(shortcut_path);
            let save_hr = unsafe { (p_vtbl.Save)(persist, shortcut_w.as_ptr(), TRUE) };
            unsafe { (p_vtbl.Release)(persist) };
            if save_hr < 0 {
                return Err(format!("IPersistFile::Save failed: 0x{:08x}", save_hr as u32));
            }
            Ok(())
        })();
        unsafe { ((*(*link).lpVtbl).Release)(link) };
        save_result
    })();
    unsafe { sys::CoUninitialize() };
    result
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (smoke, path) = match args.as_slice() {
        [p] if !p.starts_with("--") => (false, p.as_str()),
        [flag, p] if flag == "--smoke" => (true, p.as_str()),
        _ => return usage(),
    };
    match create_shortcut(smoke, path) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("Shortcut creation failed: {msg}");
            ExitCode::from(1)
        }
    }
}
