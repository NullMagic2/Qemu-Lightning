// Module: qemu_lightning.opengl.gears_acceptance
// Purpose: Exercise unchanged app-local wglgears.exe, inspect live threads/modules, and verify pixels.
// Created: 2026-12-25
// Architecture: Pure-Rust replacement for gears_acceptance.cpp.

use lightning_opengl::runtime::{
    configure_runtime, flush_stdout_report, quote_argument, sibling_file, wide_slice_to_string,
    ScopedHandle, ScopedProcess,
};
use lightning_opengl::win_ffi::{sys, to_wide, *};
use std::ffi::c_void;
use std::fs::File;
use std::io::Write;
use std::process::ExitCode;
use std::ptr::{null, null_mut};

fn inspect_processes(report_path: &str, capture_threads: bool) -> ExitCode {
    let Ok(mut report) = File::create(report_path) else {
        return ExitCode::from(2);
    };
    let processes = ScopedHandle(unsafe { sys::CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) });
    if !processes.is_valid() {
        let _ = writeln!(report, "PROCESS_SNAPSHOT_ERROR={}", unsafe { sys::GetLastError() });
        return ExitCode::from(1);
    }
    let threads = if capture_threads {
        ScopedHandle(unsafe { sys::CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) })
    } else {
        ScopedHandle::invalid()
    };

    let self_pid = unsafe { sys::GetCurrentProcessId() };
    let mut entry = PROCESSENTRY32W::default();
    let mut found = unsafe { sys::Process32FirstW(processes.0, &mut entry) };
    while found != FALSE {
        let exe = wide_slice_to_string(&entry.szExeFile);
        let interesting = exe.eq_ignore_ascii_case("wglgears.exe")
            || exe.eq_ignore_ascii_case("glfinal.exe")
            || exe.eq_ignore_ascii_case("gearcheck.exe");
        if interesting && entry.th32ProcessID != self_pid {
            let _ = writeln!(report, "PROCESS {exe} PID {}", entry.th32ProcessID);
            let mem = if capture_threads {
                ScopedHandle(unsafe {
                    sys::OpenProcess(PROCESS_VM_READ | PROCESS_QUERY_INFORMATION, FALSE, entry.th32ProcessID)
                })
            } else {
                ScopedHandle::null()
            };
            let mods = ScopedHandle(unsafe { sys::CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, entry.th32ProcessID) });
            if mods.is_valid() {
                let mut m = MODULEENTRY32W::default();
                let mut mf = unsafe { sys::Module32FirstW(mods.0, &mut m) };
                while mf != FALSE {
                    let _ = writeln!(
                        report,
                        "MODULE {:p} {} {}",
                        m.modBaseAddr,
                        m.modBaseSize,
                        wide_slice_to_string(&m.szExePath)
                    );
                    mf = unsafe { sys::Module32NextW(mods.0, &mut m) };
                }
            }
            if capture_threads && threads.is_valid() {
                let mut t = THREADENTRY32 {
                    dwSize: std::mem::size_of::<THREADENTRY32>() as DWORD,
                    ..Default::default()
                };
                let mut count = 0u32;
                let mut tf = unsafe { sys::Thread32First(threads.0, &mut t) };
                while tf != FALSE && count < 64 {
                    if t.th32OwnerProcessID == entry.th32ProcessID {
                        count += 1;
                        let th = ScopedHandle(unsafe {
                            sys::OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT, FALSE, t.th32ThreadID)
                        });
                        if th.is_valid() && unsafe { sys::SuspendThread(th.0) } != u32::MAX {
                            capture_thread_stack(&mut report, mem.0, th.0, t.th32ThreadID);
                        }
                    }
                    tf = unsafe { sys::Thread32Next(threads.0, &mut t) };
                }
            }
            let _ = report.flush();
        }
        found = unsafe { sys::Process32NextW(processes.0, &mut entry) };
    }
    let _ = report.flush();
    ExitCode::SUCCESS
}

fn capture_thread_stack(report: &mut File, mem: HANDLE, thread: HANDLE, tid: DWORD) {
    if std::mem::size_of::<usize>() == 8 {
        let mut ctx = AMD64_CONTEXT {
            ContextFlags: CONTEXT_CONTROL_AMD64,
            ..Default::default()
        };
        let captured = unsafe { sys::GetThreadContext(thread, (&mut ctx as *mut AMD64_CONTEXT).cast::<c_void>()) };
        let mut stack = [0u64; 256];
        let mut bytes = 0usize;
        if captured != FALSE {
            let dst = stack.as_mut_ptr().cast::<u8>();
            while bytes < std::mem::size_of_val(&stack) {
                let wanted = (std::mem::size_of_val(&stack) - bytes).min(96);
                let Some(addr) = ctx.Rsp.checked_add(bytes as u64) else {
                    break;
                };
                let mut copied = 0usize;
                let ok = unsafe {
                    sys::ReadProcessMemory(mem, addr as *const c_void, dst.add(bytes).cast::<c_void>(), wanted, &mut copied)
                };
                if copied > wanted {
                    break;
                }
                bytes += copied;
                if ok == FALSE || copied != wanted {
                    break;
                }
            }
        }
        let resumed = unsafe { sys::ResumeThread(thread) };
        let _ = write!(
            report,
            "THREAD {tid} CAPTURE {} RIP {:016x} RSP {:016x} RBP {:016x} STACK",
            captured as u32, ctx.Rip, ctx.Rsp, ctx.Rbp
        );
        for &word in &stack[..(bytes / 8).min(stack.len())] {
            let _ = write!(report, " {word:016x}");
        }
        let _ = writeln!(report, "\nRESUME={resumed}");
    } else {
        let mut ctx = X86_CONTEXT {
            ContextFlags: CONTEXT_CONTROL_X86,
            ..Default::default()
        };
        let captured = unsafe { sys::GetThreadContext(thread, (&mut ctx as *mut X86_CONTEXT).cast::<c_void>()) };
        let mut stack = [0u32; 256];
        let mut bytes = 0usize;
        if captured != FALSE {
            let dst = stack.as_mut_ptr().cast::<u8>();
            while bytes < std::mem::size_of_val(&stack) {
                let wanted = (std::mem::size_of_val(&stack) - bytes).min(96);
                let Some(addr) = ctx.Esp.checked_add(bytes as u32) else {
                    break;
                };
                let mut copied = 0usize;
                let ok = unsafe {
                    sys::ReadProcessMemory(mem, addr as usize as *const c_void, dst.add(bytes).cast::<c_void>(), wanted, &mut copied)
                };
                if copied > wanted {
                    break;
                }
                bytes += copied;
                if ok == FALSE || copied != wanted {
                    break;
                }
            }
        }
        let resumed = unsafe { sys::ResumeThread(thread) };
        let _ = write!(
            report,
            "THREAD {tid} CAPTURE {} EIP {:08x} ESP {:08x} EBP {:08x} STACK",
            captured as u32, ctx.Eip, ctx.Esp, ctx.Ebp
        );
        for &word in &stack[..(bytes / 4).min(stack.len())] {
            let _ = write!(report, " {word:08x}");
        }
        let _ = writeln!(report, "\nRESUME={resumed}");
    }
}

#[repr(C)]
struct WindowSearch {
    process: DWORD,
    handle: HWND,
}

unsafe extern "system" fn find_gears_window(hwnd: HWND, param: LPARAM) -> BOOL {
    let search = &mut *(param as *mut WindowSearch);
    let mut pid = 0u32;
    sys::GetWindowThreadProcessId(hwnd, &mut pid);
    if pid != search.process || !sys::GetWindow(hwnd, GW_OWNER).is_null() {
        return TRUE;
    }
    let mut title = [0u16; 128];
    sys::GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as INT);
    let text = wide_slice_to_string(&title);
    if !text.eq_ignore_ascii_case("glxgears") && !text.eq_ignore_ascii_case("wglgears") {
        return TRUE;
    }
    search.handle = hwnd;
    FALSE
}

fn log_gears_modules(pid: DWORD) {
    let snap = ScopedHandle(unsafe { sys::CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid) });
    if !snap.is_valid() {
        println!("GEARS_MODULE_ERROR={}", unsafe { sys::GetLastError() });
        return;
    }
    let mut entry = MODULEENTRY32W::default();
    let mut found = unsafe { sys::Module32FirstW(snap.0, &mut entry) };
    while found != FALSE {
        let name = wide_slice_to_string(&entry.szModule);
        if name.eq_ignore_ascii_case("opengl32.dll")
            || name.eq_ignore_ascii_case("QemuLightningOpenGL.dll")
            || name.eq_ignore_ascii_case("QemuLightningVulkan.dll")
        {
            println!("GEARS_MODULE={}", wide_slice_to_string(&entry.szExePath));
        }
        found = unsafe { sys::Module32NextW(snap.0, &mut entry) };
    }
}

fn run_iteration(prefix: &str, iteration: u32) -> bool {
    let Ok(app_w) = sibling_file("wglgears.exe") else {
        return false;
    };
    if configure_runtime().is_err() {
        return false;
    }
    let app_str = wide_slice_to_string(&app_w);
    let log_name = format!("{prefix}-{iteration}.txt");
    let log_w = to_wide(&log_name);
    let nul_w = to_wide("NUL");
    let sec = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as DWORD,
        lpSecurityDescriptor: null_mut(),
        bInheritHandle: TRUE,
    };
    let output = ScopedHandle(unsafe {
        sys::CreateFileW(log_w.as_ptr(), GENERIC_WRITE | GENERIC_READ, FILE_SHARE_READ, &sec, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, null_mut())
    });
    let input = ScopedHandle(unsafe {
        sys::CreateFileW(nul_w.as_ptr(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, &sec, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, null_mut())
    });
    if !output.is_valid() || !input.is_valid() {
        println!("GEARS_LOG_ERROR={}", unsafe { sys::GetLastError() });
        return false;
    }

    let mut startup = STARTUPINFOW::default();
    startup.dwFlags = STARTF_USESTDHANDLES;
    startup.hStdOutput = output.0;
    startup.hStdError = output.0;
    startup.hStdInput = input.0;
    let mut child = ScopedProcess::default();
    let mut cmd_w = to_wide(&format!("{} -info", quote_argument(&app_str)));
    println!("GEARS_CREATE_BEGIN={app_str}");
    flush_stdout_report();
    if unsafe {
        sys::CreateProcessW(app_w.as_ptr(), cmd_w.as_mut_ptr(), null(), null(), TRUE, 0, null_mut(), null(), &startup, &mut child.handles)
    } == FALSE
    {
        println!("GEARS_CREATE_ERROR={}", unsafe { sys::GetLastError() });
        return false;
    }
    unsafe {
        sys::SetHandleInformation(output.0, HANDLE_FLAG_INHERIT, 0);
        sys::SetHandleInformation(input.0, HANDLE_FLAG_INHERIT, 0);
    }

    let mut search = WindowSearch {
        process: child.handles.dwProcessId,
        handle: null_mut(),
    };
    let begin = unsafe { sys::GetTickCount() };
    while search.handle.is_null()
        && unsafe { sys::GetTickCount() }.wrapping_sub(begin) < 30_000
        && unsafe { sys::WaitForSingleObject(child.handles.hProcess, 0) } == WAIT_TIMEOUT
    {
        unsafe {
            sys::EnumWindows(find_gears_window, (&mut search as *mut WindowSearch) as LPARAM);
            sys::Sleep(20);
        }
    }
    println!(
        "GEARS_ITERATION={iteration} PID={} WINDOW={:p}",
        child.handles.dwProcessId, search.handle
    );
    flush_stdout_report();

    let mut pixels = false;
    if !search.handle.is_null() {
        unsafe {
            sys::ShowWindowAsync(search.handle, SW_MAXIMIZE);
            sys::SetWindowPos(
                search.handle,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_ASYNCWINDOWPOS,
            );
            sys::SetForegroundWindow(search.handle);
        }
        let drawing = unsafe { sys::GetTickCount() };
        while unsafe { sys::GetTickCount() }.wrapping_sub(drawing) < 5_000
            && unsafe { sys::WaitForSingleObject(child.handles.hProcess, 0) } == WAIT_TIMEOUT
        {
            unsafe { sys::Sleep(20) };
        }
        log_gears_modules(child.handles.dwProcessId);
        let mut client = RECT::default();
        unsafe { sys::GetClientRect(search.handle, &mut client) };
        let dc = unsafe { sys::GetDC(search.handle) };
        let (mut red, mut green, mut blue) = (0u32, 0u32, 0u32);
        if !dc.is_null() && client.right > 0 && client.bottom > 0 {
            for y in 1..20 {
                for x in 1..20 {
                    let color = unsafe { sys::GetPixel(dc, x * client.right / 20, y * client.bottom / 20) };
                    if color == CLR_INVALID {
                        continue;
                    }
                    let (r, g, b) = (
                        get_r_value(color) as u32,
                        get_g_value(color) as u32,
                        get_b_value(color) as u32,
                    );
                    if r > 80 && r > g * 2 && r > b * 2 {
                        red += 1;
                    }
                    if g > 80 && g > r * 2 && g > b * 2 {
                        green += 1;
                    }
                    if b > 80 && b > r * 2 && b > g * 2 {
                        blue += 1;
                    }
                }
            }
            unsafe { sys::ReleaseDC(search.handle, dc) };
        }
        pixels = red != 0 && green != 0 && blue != 0;
        println!(
            "GEARS_CLIENT={}x{} RED={red} GREEN={green} BLUE={blue} PIXELS={}",
            client.right,
            client.bottom,
            if pixels { "PASS" } else { "FAIL" }
        );
        unsafe { sys::PostMessageW(search.handle, WM_CLOSE, 0, 0) };
    }

    let closed = unsafe { sys::WaitForSingleObject(child.handles.hProcess, 10_000) } == WAIT_OBJECT_0;
    let mut exit_code = STILL_ACTIVE;
    unsafe { sys::GetExitCodeProcess(child.handles.hProcess, &mut exit_code) };
    println!("GEARS_NORMAL_CLOSE={} EXIT={exit_code}", u32::from(closed));
    flush_stdout_report();

    unsafe {
        sys::FlushFileBuffers(output.0);
        sys::SetFilePointer(output.0, 0, null_mut(), FILE_BEGIN);
    }
    let mut buf = vec![0u8; 8192];
    let mut bytes = 0u32;
    if unsafe { sys::ReadFile(output.0, buf.as_mut_ptr().cast::<c_void>(), (buf.len() - 1) as DWORD, &mut bytes, null_mut()) } != FALSE {
        let text = String::from_utf8_lossy(&buf[..bytes as usize]);
        println!("GEARS_CHILD_OUTPUT_BEGIN\n{text}\nGEARS_CHILD_OUTPUT_END");
    }
    pixels && closed && exit_code == 0
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [flag, path] if flag == "--inspect" => inspect_processes(path, true),
        [flag, path] if flag == "--modules" => inspect_processes(path, false),
        [prefix] if !prefix.is_empty() && prefix.len() < MAX_PATH - 8 => {
            let first = run_iteration(prefix, 1);
            let second = first && run_iteration(prefix, 2);
            println!(
                "{}",
                if first && second {
                    "LIGHTNING_ORIGINAL_GEARS_PASS"
                } else {
                    "LIGHTNING_ORIGINAL_GEARS_FAIL"
                }
            );
            flush_stdout_report();
            if first && second {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        _ => ExitCode::from(2),
    }
}
