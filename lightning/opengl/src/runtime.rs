// Module: qemu_lightning.opengl.runtime
// Purpose: Runtime path/environment selection, Windows argument quoting, and child process launching.
// Created: 2026-12-25
// Architecture: Unifies runtime.{hpp,cpp}, child_process.{hpp,cpp}, child_process_nt5.cpp, and owned_report.hpp.

use crate::win_ffi::{self, sys, *};
use std::ffi::c_void;
use std::io::Write;
use std::mem::size_of;
use std::ptr::{null, null_mut};

pub const MAXIMUM_COMMAND_LINE: usize = 32_767;
pub const MINIMUM_SWAP_INTERVAL: i32 = 0;
pub const MAXIMUM_SWAP_INTERVAL: i32 = 4;

pub struct ScopedHandle(pub HANDLE);

impl ScopedHandle {
    pub fn invalid() -> Self {
        Self(INVALID_HANDLE_VALUE)
    }

    pub fn null() -> Self {
        Self(null_mut())
    }

    pub fn is_valid(&self) -> bool {
        !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE
    }
}

impl Drop for ScopedHandle {
    fn drop(&mut self) {
        if self.is_valid() {
            // SAFETY: Handle is owned and valid.
            unsafe {
                sys::CloseHandle(self.0);
            }
        }
    }
}

pub struct ScopedProcess {
    pub handles: PROCESS_INFORMATION,
}

impl Default for ScopedProcess {
    fn default() -> Self {
        Self {
            handles: PROCESS_INFORMATION::default(),
        }
    }
}

impl Drop for ScopedProcess {
    fn drop(&mut self) {
        // SAFETY: Handles owned by ScopedProcess are closed once on drop.
        unsafe {
            if !self.handles.hThread.is_null() {
                sys::CloseHandle(self.handles.hThread);
            }
            if !self.handles.hProcess.is_null() {
                sys::CloseHandle(self.handles.hProcess);
            }
        }
    }
}

pub fn validate_trusted_basename(basename: &str) -> Result<(), DWORD> {
    if basename.is_empty()
        || basename.contains('\\')
        || basename.contains('/')
        || basename.contains(':')
    {
        return Err(ERROR_BAD_PATHNAME);
    }
    Ok(())
}

pub fn sibling_file(basename: &str) -> Result<Vec<u16>, DWORD> {
    validate_trusted_basename(basename)?;
    let suffix: Vec<u16> = basename.encode_utf16().collect();
    let mut buf = vec![0u16; 32_768];
    // SAFETY: GetModuleFileNameW writes up to buf.len() UTF-16 code units.
    let len = unsafe { sys::GetModuleFileNameW(null_mut(), buf.as_mut_ptr(), buf.len() as DWORD) } as usize;
    if len == 0 {
        // SAFETY: GetLastError is always safe.
        return Err(unsafe { sys::GetLastError() });
    }
    if len >= buf.len() {
        return Err(ERROR_FILENAME_EXCED_RANGE);
    }
    let Some(slash) = buf[..len].iter().rposition(|&c| c == b'\\' as u16 || c == b'/' as u16) else {
        return Err(ERROR_BAD_PATHNAME);
    };
    let prefix = slash + 1;
    if prefix + suffix.len() >= buf.len() {
        return Err(ERROR_FILENAME_EXCED_RANGE);
    }
    let mut out = Vec::with_capacity(prefix + suffix.len() + 1);
    out.extend_from_slice(&buf[..prefix]);
    out.extend_from_slice(&suffix);
    out.push(0);
    Ok(out)
}

fn file_identity(path_w: &[u16]) -> Result<BY_HANDLE_FILE_INFORMATION, DWORD> {
    // SAFETY: path_w is NUL-terminated UTF-16.
    let handle = ScopedHandle(unsafe {
        sys::CreateFileW(
            path_w.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        )
    });
    if !handle.is_valid() {
        return Err(unsafe { sys::GetLastError() });
    }
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { sys::GetFileInformationByHandle(handle.0, &mut info) } == FALSE {
        return Err(unsafe { sys::GetLastError() });
    }
    Ok(info)
}

pub fn verify_loaded_module(module: HMODULE, expected_w: &[u16]) -> Result<Vec<u16>, DWORD> {
    if module.is_null() || expected_w.is_empty() || expected_w[0] == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let mut buf = vec![0u16; 32_768];
    let len = unsafe { sys::GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as DWORD) } as usize;
    if len == 0 {
        return Err(unsafe { sys::GetLastError() });
    }
    if len >= buf.len() {
        return Err(ERROR_FILENAME_EXCED_RANGE);
    }
    let actual = buf[..=len].to_vec();
    let expected_info = file_identity(expected_w)?;
    let actual_info = file_identity(&actual)?;
    if expected_info.dwVolumeSerialNumber != actual_info.dwVolumeSerialNumber
        || expected_info.nFileIndexHigh != actual_info.nFileIndexHigh
        || expected_info.nFileIndexLow != actual_info.nFileIndexLow
    {
        return Err(ERROR_INVALID_DLL);
    }
    Ok(actual)
}

pub fn configure_manifest_environment(path_w: &[u16]) -> Result<(), DWORD> {
    let attrs = unsafe { sys::GetFileAttributesW(path_w.as_ptr()) };
    if attrs == INVALID_FILE_ATTRIBUTES {
        return Err(unsafe { sys::GetLastError() });
    }
    if (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0 {
        return Err(ERROR_FILE_INVALID);
    }
    let pairs: [(&str, Vec<u16>); 4] = [
        ("GALLIUM_DRIVER", to_wide("zink")),
        ("LIBGL_ALWAYS_SOFTWARE", to_wide("false")),
        ("VK_DRIVER_FILES", path_w.to_vec()),
        ("VK_ICD_FILENAMES", path_w.to_vec()),
    ];
    for (name, value) in pairs {
        let name_w = to_wide(name);
        if unsafe { sys::SetEnvironmentVariableW(name_w.as_ptr(), value.as_ptr()) } == FALSE {
            return Err(unsafe { sys::GetLastError() });
        }
    }
    Ok(())
}

pub fn configure_runtime() -> Result<Vec<u16>, DWORD> {
    let manifest = sibling_file("QemuLightningVulkan.json")?;
    configure_manifest_environment(&manifest)?;
    Ok(manifest)
}

pub fn require_interactive_window_station() -> Result<(), DWORD> {
    let station = unsafe { sys::GetProcessWindowStation() };
    if station.is_null() {
        return Err(unsafe { sys::GetLastError() });
    }
    let mut flags = USEROBJECTFLAGS::default();
    let mut needed = 0u32;
    let ok = unsafe {
        sys::GetUserObjectInformationW(
            station,
            UOI_FLAGS,
            (&mut flags as *mut USEROBJECTFLAGS).cast::<c_void>(),
            size_of::<USEROBJECTFLAGS>() as DWORD,
            &mut needed,
        )
    };
    if ok == FALSE {
        return Err(unsafe { sys::GetLastError() });
    }
    if (flags.dwFlags & WSF_VISIBLE) == 0 {
        return Err(ERROR_ACCESS_DENIED);
    }
    Ok(())
}

/// Quotes one argument using Windows `CommandLineToArgvW` backslash/quote rules.
pub fn quote_argument(argument: &str) -> String {
    if argument.is_empty() {
        return "\"\"".to_string();
    }
    let needs_quotes = argument
        .chars()
        .any(|c| c == ' ' || c == '\t' || c == '"');
    if !needs_quotes {
        return argument.to_string();
    }
    let mut quoted = String::with_capacity(argument.len() + 2);
    quoted.push('"');
    let mut backslashes = 0usize;
    for ch in argument.chars() {
        if ch == '\\' {
            backslashes += 1;
        } else if ch == '"' {
            for _ in 0..(backslashes * 2 + 1) {
                quoted.push('\\');
            }
            quoted.push('"');
            backslashes = 0;
        } else {
            for _ in 0..backslashes {
                quoted.push('\\');
            }
            backslashes = 0;
            quoted.push(ch);
        }
    }
    for _ in 0..(backslashes * 2) {
        quoted.push('\\');
    }
    quoted.push('"');
    quoted
}

/// Pure-Rust implementation of Windows `CommandLineToArgvW` argument parsing (post-argv[0])
/// used to verify exact round-trip quoting in unit tests on every host OS.
pub fn parse_windows_args(cmd: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = cmd.chars().peekable();
    loop {
        while matches!(chars.peek(), Some(' ' | '\t')) {
            chars.next();
        }
        if chars.peek().is_none() {
            break;
        }
        let mut arg = String::new();
        let mut in_quotes = false;
        while let Some(&ch) = chars.peek() {
            if !in_quotes && (ch == ' ' || ch == '\t') {
                break;
            }
            if ch == '\\' {
                let mut slashes = 0usize;
                while matches!(chars.peek(), Some('\\')) {
                    chars.next();
                    slashes += 1;
                }
                if matches!(chars.peek(), Some('"')) {
                    for _ in 0..(slashes / 2) {
                        arg.push('\\');
                    }
                    if slashes % 2 == 1 {
                        chars.next();
                        arg.push('"');
                    }
                } else {
                    for _ in 0..slashes {
                        arg.push('\\');
                    }
                }
            } else if ch == '"' {
                chars.next();
                if in_quotes && matches!(chars.peek(), Some('"')) {
                    chars.next();
                    arg.push('"');
                } else {
                    in_quotes = !in_quotes;
                }
            } else {
                chars.next();
                arg.push(ch);
            }
        }
        out.push(arg);
    }
    out
}

pub fn parse_swap_interval(text: &str) -> Option<i32> {
    let bytes = text.as_bytes();
    if bytes.len() != 1 || !bytes[0].is_ascii_digit() {
        return None;
    }
    let val = (bytes[0] - b'0') as i32;
    if (MINIMUM_SWAP_INTERVAL..=MAXIMUM_SWAP_INTERVAL).contains(&val) {
        Some(val)
    } else {
        None
    }
}

pub fn valid_child_command(application: &str, command_line: &str) -> bool {
    !application.is_empty()
        && !command_line.is_empty()
        && command_line.encode_utf16().count() < MAXIMUM_COMMAND_LINE
}

#[repr(C)]
struct ChildWindow {
    process_id: DWORD,
    window: HWND,
}

unsafe extern "system" fn find_child_window(window: HWND, param: LPARAM) -> BOOL {
    let child = &mut *(param as *mut ChildWindow);
    let mut owner = 0u32;
    sys::GetWindowThreadProcessId(window, &mut owner);
    if owner != child.process_id
        || sys::IsWindowVisible(window) == FALSE
        || !sys::GetWindow(window, GW_OWNER).is_null()
    {
        return TRUE;
    }
    child.window = window;
    FALSE
}

pub fn maximize_child(process: &ScopedProcess) {
    // SAFETY: process.handles.hProcess is a live child process handle.
    unsafe {
        sys::WaitForInputIdle(process.handles.hProcess, 10_000);
        let mut child = ChildWindow {
            process_id: process.handles.dwProcessId,
            window: null_mut(),
        };
        let started = sys::GetTickCount();
        loop {
            sys::EnumWindows(find_child_window, (&mut child as *mut ChildWindow) as LPARAM);
            if !child.window.is_null() {
                sys::ShowWindowAsync(child.window, SW_MAXIMIZE);
                sys::SetForegroundWindow(child.window);
                return;
            }
            if sys::WaitForSingleObject(process.handles.hProcess, 20) != WAIT_TIMEOUT {
                return;
            }
            if sys::GetTickCount().wrapping_sub(started) >= 10_000 {
                return;
            }
        }
    }
}

pub fn wait_child(process: &ScopedProcess) -> Result<DWORD, DWORD> {
    // SAFETY: process.handles.hProcess is valid.
    unsafe {
        let waited = sys::WaitForSingleObject(process.handles.hProcess, INFINITE);
        if waited != WAIT_OBJECT_0 {
            return Err(if waited == WAIT_FAILED {
                sys::GetLastError()
            } else {
                ERROR_GEN_FAILURE
            });
        }
        let mut exit_code = 0u32;
        if sys::GetExitCodeProcess(process.handles.hProcess, &mut exit_code) == FALSE {
            return Err(sys::GetLastError());
        }
        Ok(exit_code)
    }
}

fn clone_standard_handle(std_id: DWORD, access: DWORD) -> Result<ScopedHandle, DWORD> {
    // SAFETY: Duplicates a standard handle or opens NUL with inheritance enabled.
    unsafe {
        let current = sys::GetStdHandle(std_id);
        let mut duplicated = null_mut();
        if !current.is_null() && current != INVALID_HANDLE_VALUE {
            let proc = sys::GetCurrentProcess();
            if sys::DuplicateHandle(proc, current, proc, &mut duplicated, 0, TRUE, DUPLICATE_SAME_ACCESS) != FALSE {
                return Ok(ScopedHandle(duplicated));
            }
        }
        let sec = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as DWORD,
            lpSecurityDescriptor: null_mut(),
            bInheritHandle: TRUE,
        };
        let nul = to_wide("NUL");
        let h = sys::CreateFileW(
            nul.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            &sec,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            return Err(sys::GetLastError());
        }
        Ok(ScopedHandle(h))
    }
}

/// Launches a child process with a Vista+ `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` whitelist for
/// standard handles (preventing leaking private handles), falling back cleanly to a
/// non-inheriting `CreateProcessW` on NT5/ReactOS.
pub fn run_child_process(application: &str, command_line: &str, maximize: bool) -> Result<DWORD, DWORD> {
    if !valid_child_command(application, command_line) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let app_w = to_wide(application);
    let mut cmd_w = to_wide(command_line);
    let mut process = ScopedProcess::default();

    // Try Vista+ handle-list whitelisting first.
    let mut attr_size = 0usize;
    // SAFETY: Probing required attribute list size with null buffer.
    unsafe {
        sys::InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut attr_size);
    }
    let launched = if attr_size > 0 {
        let stdin_h = clone_standard_handle(STD_INPUT_HANDLE, GENERIC_READ)?;
        let stdout_h = clone_standard_handle(STD_OUTPUT_HANDLE, GENERIC_WRITE)?;
        let stderr_h = clone_standard_handle(STD_ERROR_HANDLE, GENERIC_WRITE)?;
        let mut handle_list = [stdin_h.0, stdout_h.0, stderr_h.0];
        let mut attr_buf = vec![0u8; attr_size];
        let attr_ptr = attr_buf.as_mut_ptr().cast::<c_void>();
        // SAFETY: attr_buf is sized per InitializeProcThreadAttributeList.
        let ok = unsafe {
            if sys::InitializeProcThreadAttributeList(attr_ptr, 1, 0, &mut attr_size) == FALSE {
                false
            } else {
                let updated = sys::UpdateProcThreadAttribute(
                    attr_ptr,
                    0,
                    PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                    handle_list.as_mut_ptr().cast::<c_void>(),
                    size_of::<[HANDLE; 3]>(),
                    null_mut(),
                    null_mut(),
                ) != FALSE;
                let created = if updated {
                    let mut startup = STARTUPINFOEXW::default();
                    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
                    startup.StartupInfo.hStdInput = stdin_h.0;
                    startup.StartupInfo.hStdOutput = stdout_h.0;
                    startup.StartupInfo.hStdError = stderr_h.0;
                    startup.lpAttributeList = attr_ptr;
                    sys::CreateProcessW(
                        app_w.as_ptr(),
                        cmd_w.as_mut_ptr(),
                        null(),
                        null(),
                        TRUE,
                        EXTENDED_STARTUPINFO_PRESENT,
                        null_mut(),
                        null(),
                        &startup.StartupInfo as *const STARTUPINFOW,
                        &mut process.handles,
                    ) != FALSE
                } else {
                    false
                };
                sys::DeleteProcThreadAttributeList(attr_ptr);
                created
            }
        };
        ok
    } else {
        // NT5 fallback: inherit no handles.
        let startup = STARTUPINFOW::default();
        // SAFETY: app_w and cmd_w are NUL-terminated UTF-16 buffers.
        unsafe {
            sys::CreateProcessW(
                app_w.as_ptr(),
                cmd_w.as_mut_ptr(),
                null(),
                null(),
                FALSE,
                0,
                null_mut(),
                null(),
                &startup,
                &mut process.handles,
            ) != FALSE
        }
    };

    if !launched {
        return Err(unsafe { sys::GetLastError() });
    }
    if maximize {
        maximize_child(&process);
    }
    wait_child(&process)
}

pub fn flush_stdout_report() {
    let _ = std::io::stdout().flush();
    #[cfg(windows)]
    unsafe {
        let prev = sys::GetLastError();
        let h = sys::GetStdHandle(STD_OUTPUT_HANDLE);
        if !h.is_null() && h != INVALID_HANDLE_VALUE && sys::GetFileType(h) == FILE_TYPE_DISK {
            sys::FlushFileBuffers(h);
        }
        sys::SetLastError(prev);
    }
}

pub fn wide_slice_to_string(w: &[u16]) -> String {
    win_ffi::from_wide_slice(w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_argument_round_trips_all_windows_fixtures() {
        let fixtures = [
            "",
            "ordinary",
            "two words",
            "quoted\"value",
            "trailing\\",
            "\\\\server\\directory with space\\",
            "mixed\\\"quotes\\",
            "Unicode \u{03a9} \u{00e1}",
            "space and \"quote\" and trailing slash\\",
        ];
        let mut command = String::from("application.exe");
        for fixture in fixtures {
            command.push(' ');
            command.push_str(&quote_argument(fixture));
        }
        let parsed = parse_windows_args(&command);
        assert_eq!(parsed.len(), fixtures.len() + 1);
        assert_eq!(parsed[0], "application.exe");
        for (idx, expected) in fixtures.iter().enumerate() {
            assert_eq!(parsed[idx + 1], *expected, "mismatch at fixture {idx}");
        }
    }

    #[test]
    fn basename_and_command_validation_reject_unsafe_inputs() {
        assert!(validate_trusted_basename("QemuLightningVulkan.json").is_ok());
        assert_eq!(validate_trusted_basename(""), Err(ERROR_BAD_PATHNAME));
        assert_eq!(validate_trusted_basename("..\\escape.json"), Err(ERROR_BAD_PATHNAME));
        assert_eq!(validate_trusted_basename("C:escape.json"), Err(ERROR_BAD_PATHNAME));
        assert_eq!(validate_trusted_basename("sub/file.dll"), Err(ERROR_BAD_PATHNAME));

        assert!(!valid_child_command("", "cmd"));
        assert!(!valid_child_command("app.exe", ""));
        assert!(valid_child_command("app.exe", "app.exe --flag"));
        assert!(!valid_child_command("app.exe", &"a".repeat(MAXIMUM_COMMAND_LINE)));
    }

    #[test]
    fn swap_interval_parser_enforces_single_digit_bounds() {
        for v in 0..=4 {
            assert_eq!(parse_swap_interval(&v.to_string()), Some(v));
        }
        for bad in ["", "-1", "5", "00", "1 ", "abc"] {
            assert_eq!(parse_swap_interval(bad), None);
        }
    }
}
