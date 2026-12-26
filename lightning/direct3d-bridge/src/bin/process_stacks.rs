//! Module: lightning.direct3d_bridge.process_stacks
//! Purpose: Pure-Rust replacement for `lightning/validation/process-stacks.c`.
//! Created: 2026-12-25
//! Architecture: Captures native AMD64 thread stacks for an owned test PID via ToolHelp32
//! and dynamically loaded `dbghelp.dll` without injection, resuming every thread before
//! formatting and reporting `ObjectName` when blocked inside `NtCreateFile`/`NtOpenFile`.

use core::ffi::{c_char, c_void, CStr};
use core::ptr;
use std::{env, process::ExitCode};

use lightning_direct3d_bridge::{
    d3d_common::get_proc,
    win_ffi::*,
};

type PfnSymSetOptions = unsafe extern "system" fn(DWORD) -> DWORD;
type PfnSymInitialize = unsafe extern "system" fn(HANDLE, *const c_char, BOOL) -> BOOL;
type PfnSymCleanup = unsafe extern "system" fn(HANDLE) -> BOOL;
type PfnSymGetModuleInfo64 =
    unsafe extern "system" fn(HANDLE, u64, *mut IMAGEHLP_MODULE64) -> BOOL;
type PfnStackWalk64 = unsafe extern "system" fn(
    DWORD,
    HANDLE,
    HANDLE,
    *mut STACKFRAME64,
    *mut c_void,
    *const c_void,
    FARPROC,
    FARPROC,
    *const c_void,
) -> BOOL;

unsafe fn pending_file(process: HANDLE, attributes: u64) {
    let mut name_addr = 0u64;
    let mut buffer = 0u64;
    let mut length = 0u16;
    let mut read = 0usize;
    if sys::ReadProcessMemory(
        process,
        (attributes.wrapping_add(16)) as usize as *const c_void,
        &mut name_addr as *mut u64 as *mut c_void,
        8,
        &mut read,
    ) == 0
        || read != 8
        || name_addr == 0
    {
        return;
    }
    if sys::ReadProcessMemory(
        process,
        name_addr as usize as *const c_void,
        &mut length as *mut u16 as *mut c_void,
        2,
        &mut read,
    ) == 0
        || read != 2
        || length == 0
        || length > 1024
        || (length & 1) != 0
    {
        return;
    }
    if sys::ReadProcessMemory(
        process,
        (name_addr.wrapping_add(8)) as usize as *const c_void,
        &mut buffer as *mut u64 as *mut c_void,
        8,
        &mut read,
    ) == 0
        || read != 8
        || buffer == 0
    {
        return;
    }
    let mut name = [0u16; 513];
    if sys::ReadProcessMemory(
        process,
        buffer as usize as *const c_void,
        name.as_mut_ptr() as *mut c_void,
        length as usize,
        &mut read,
    ) != 0
        && read == length as usize
    {
        println!("  pending_file={}", from_wide_nul(&name[..(length as usize / 2)]));
    }
}

fn run() -> u8 {
    let mut args = env::args().skip(1);
    let (Some(pid_str), None) = (args.next(), args.next()) else {
        eprintln!("usage: process_stacks PID");
        return 2;
    };
    let Ok(pid) = pid_str.parse::<u32>() else {
        return 2;
    };
    if pid == 0 {
        return 2;
    }

    unsafe {
        let dbghelp = sys::LoadLibraryW(to_wide("dbghelp.dll").as_ptr());
        if dbghelp.is_null() {
            eprintln!("dbghelp.dll unavailable");
            return 4;
        }
        let (
            Some(sym_set_options),
            Some(sym_initialize),
            Some(sym_cleanup),
            Some(sym_get_module_info),
            Some(stack_walk64),
        ): (
            Option<PfnSymSetOptions>,
            Option<PfnSymInitialize>,
            Option<PfnSymCleanup>,
            Option<PfnSymGetModuleInfo64>,
            Option<PfnStackWalk64>,
        ) = (
            get_proc(dbghelp, "SymSetOptions"),
            get_proc(dbghelp, "SymInitialize"),
            get_proc(dbghelp, "SymCleanup"),
            get_proc(dbghelp, "SymGetModuleInfo64"),
            get_proc(dbghelp, "StackWalk64"),
        ) else {
            sys::FreeLibrary(dbghelp);
            return 4;
        };
        let fn_table_access = sys::GetProcAddress(dbghelp, c"SymFunctionTableAccess64".as_ptr());
        let get_mod_base = sys::GetProcAddress(dbghelp, c"SymGetModuleBase64".as_ptr());

        let process = sys::OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid);
        if process.is_null() {
            println!("open_process_error={}", sys::GetLastError());
            sys::FreeLibrary(dbghelp);
            return 3;
        }
        sym_set_options(SYMOPT_DEFERRED_LOADS | SYMOPT_FAIL_CRITICAL_ERRORS | SYMOPT_NO_PROMPTS);
        if sym_initialize(process, c"".as_ptr(), 1) == 0 {
            sys::CloseHandle(process);
            sys::FreeLibrary(dbghelp);
            return 4;
        }
        let snapshot = sys::CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            sym_cleanup(process);
            sys::CloseHandle(process);
            sys::FreeLibrary(dbghelp);
            return 5;
        }

        let own_ntdll = sys::GetModuleHandleW(to_wide("ntdll.dll").as_ptr());
        let own_base = own_ntdll as usize as u64;
        let create_rva = if !own_ntdll.is_null() {
            (sys::GetProcAddress(own_ntdll, c"NtCreateFile".as_ptr()) as usize as u64)
                .saturating_sub(own_base)
        } else {
            0
        };
        let open_rva = if !own_ntdll.is_null() {
            (sys::GetProcAddress(own_ntdll, c"NtOpenFile".as_ptr()) as usize as u64)
                .saturating_sub(own_base)
        } else {
            0
        };

        let mut entry = THREADENTRY32 {
            dwSize: core::mem::size_of::<THREADENTRY32>() as DWORD,
            ..Default::default()
        };
        if sys::Thread32First(snapshot, &mut entry) != 0 {
            loop {
                if entry.th32OwnerProcessID == pid {
                    let thread = sys::OpenThread(
                        THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION,
                        0,
                        entry.th32ThreadID,
                    );
                    if !thread.is_null() {
                        let mut ctx = AMD64_CONTEXT::default();
                        ctx.ContextFlags = CONTEXT_AMD64_FULL;
                        let mut addresses = [0u64; 24];
                        let mut count = 0usize;
                        let mut attributes = 0u64;
                        if sys::SuspendThread(thread) != u32::MAX {
                            if sys::GetThreadContext(thread, &mut ctx) != 0 {
                                attributes = ctx.R8;
                                let mut frame = STACKFRAME64::default();
                                frame.AddrPC.Offset = ctx.Rip;
                                frame.AddrPC.Mode = ADDR_MODE_FLAT;
                                frame.AddrStack.Offset = ctx.Rsp;
                                frame.AddrStack.Mode = ADDR_MODE_FLAT;
                                frame.AddrFrame.Offset = ctx.Rbp;
                                frame.AddrFrame.Mode = ADDR_MODE_FLAT;
                                addresses[count] = ctx.Rip;
                                count += 1;
                                for _ in 0..24 {
                                    if count >= addresses.len() {
                                        break;
                                    }
                                    if stack_walk64(
                                        IMAGE_FILE_MACHINE_AMD64,
                                        process,
                                        thread,
                                        &mut frame,
                                        &mut ctx as *mut AMD64_CONTEXT as *mut c_void,
                                        ptr::null(),
                                        fn_table_access,
                                        get_mod_base,
                                        ptr::null(),
                                    ) == 0
                                    {
                                        break;
                                    }
                                    if frame.AddrPC.Offset == 0 {
                                        break;
                                    }
                                    if addresses[count - 1] == frame.AddrPC.Offset {
                                        continue;
                                    }
                                    addresses[count] = frame.AddrPC.Offset;
                                    count += 1;
                                }
                            }
                            sys::ResumeThread(thread);
                        }
                        sys::CloseHandle(thread);

                        println!("thread={} frames={count}", entry.th32ThreadID);
                        for (i, &addr) in addresses.iter().take(count).enumerate() {
                            let mut module = IMAGEHLP_MODULE64::default();
                            if sym_get_module_info(process, addr, &mut module) != 0 {
                                let name = CStr::from_ptr(module.ModuleName.as_ptr())
                                    .to_string_lossy();
                                let rva = addr.saturating_sub(module.BaseOfImage);
                                if i == 0
                                    && name.eq_ignore_ascii_case("ntdll")
                                    && ((create_rva != 0 && rva >= create_rva && rva < create_rva + 32)
                                        || (open_rva != 0 && rva >= open_rva && rva < open_rva + 32))
                                {
                                    pending_file(process, attributes);
                                }
                                println!("  {name}+0x{rva:x}");
                            } else {
                                println!("  unknown:0x{addr:x}");
                            }
                        }
                    }
                }
                if sys::Thread32Next(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }
        sys::CloseHandle(snapshot);
        sym_cleanup(process);
        sys::CloseHandle(process);
        sys::FreeLibrary(dbghelp);
    }
    0
}

fn main() -> ExitCode {
    ExitCode::from(run())
}
