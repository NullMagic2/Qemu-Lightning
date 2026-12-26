// Module: qemu_lightning.opengl.loader_context_acceptance
// Purpose: Bound a legacy WGL loader-callout DLL inside a uniquely owned child process.
// Created: 2026-12-25
// Architecture: Pure-Rust replacement for loader_context_acceptance.cpp; no static OpenGL import.

use lightning_opengl::win_ffi::{sys, *};
use std::process::ExitCode;
use std::ptr::{null, null_mut};

fn debug_log(msg: &str) {
    let mut bytes = msg.as_bytes().to_vec();
    bytes.push(0);
    unsafe { sys::OutputDebugStringA(bytes.as_ptr()) };
}

fn run_child() -> ExitCode {
    debug_log("LOADER_CONTEXT before_LoadLibrary\n");
    let mut path = [0u8; MAX_PATH];
    let len = unsafe { sys::GetModuleFileNameA(null_mut(), path.as_mut_ptr(), path.len() as DWORD) } as usize;
    if len == 0 || len >= path.len() {
        return ExitCode::from(2);
    }
    let Some(slash) = path[..len].iter().rposition(|&b| b == b'\\') else {
        return ExitCode::from(2);
    };
    const LIB: &[u8] = b"QemuLightningOpenGLLoaderCallout.dll\0";
    if slash + 1 + LIB.len() > path.len() {
        return ExitCode::from(2);
    }
    path[slash + 1..slash + 1 + LIB.len()].copy_from_slice(LIB);
    let module = unsafe { sys::LoadLibraryA(path.as_ptr()) };
    if module.is_null() {
        return ExitCode::from(2);
    }
    let released = unsafe { sys::FreeLibrary(module) };
    debug_log("LOADER_CONTEXT after_FreeLibrary\n");
    if released != FALSE {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(3)
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() == 1 && args[0] == "--child" {
        return run_child();
    }
    let mut path = [0u8; MAX_PATH];
    let len = unsafe { sys::GetModuleFileNameA(null_mut(), path.as_mut_ptr(), path.len() as DWORD) } as usize;
    if len == 0 || len >= path.len() {
        return ExitCode::from(9);
    }
    let exe = String::from_utf8_lossy(&path[..len]).into_owned();
    let mut cmd = format!("\"{exe}\" --child\0").into_bytes();
    let startup = STARTUPINFOA::default();
    let mut proc_info = PROCESS_INFORMATION::default();
    if unsafe {
        sys::CreateProcessA(
            path.as_ptr(),
            cmd.as_mut_ptr(),
            null(),
            null(),
            FALSE,
            0,
            null_mut(),
            null(),
            &startup,
            &mut proc_info,
        )
    } == FALSE
    {
        return ExitCode::from(10);
    }
    unsafe { sys::CloseHandle(proc_info.hThread) };
    const CHILD_TIMEOUT_MS: DWORD = 15_000;
    let wait = unsafe { sys::WaitForSingleObject(proc_info.hProcess, CHILD_TIMEOUT_MS) };
    let mut code = 0u32;
    let success = wait == WAIT_OBJECT_0
        && unsafe { sys::GetExitCodeProcess(proc_info.hProcess, &mut code) } != FALSE
        && code == 0;
    if wait == WAIT_TIMEOUT {
        unsafe {
            sys::TerminateProcess(proc_info.hProcess, ERROR_TIMEOUT);
            sys::WaitForSingleObject(proc_info.hProcess, CHILD_TIMEOUT_MS);
        }
    }
    unsafe { sys::CloseHandle(proc_info.hProcess) };
    debug_log(&format!(
        "LOADER_CONTEXT parent success={} wait={wait} exit={code}\n",
        u32::from(success)
    ));
    if success {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(11)
    }
}
