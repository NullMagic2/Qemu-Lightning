//! Module: lightning.transfers.win32.process
//! Purpose: Safe RAII Win32 process, job, mutex, and snapshot helpers.
//! Created: 2026-12-24
//! Architecture: Replaces legacy windows_support.rs and scattered OpenProcess/Wait FFI.

#![allow(dead_code)]

use super::{ffi, from_wide_nul, wide, OwnedHandle};
use std::{
    ffi::OsString,
    io,
    os::windows::{ffi::OsStringExt, io::AsRawHandle},
    path::PathBuf,
    ptr,
};

pub const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
pub const PROCESS_SYNCHRONIZE: u32 = 0x0010_0000;

const JOB_EXTENDED_LIMIT_INFORMATION: u32 = 9;
const JOB_KILL_ON_CLOSE: u32 = 0x2000;
const SNAPSHOT_PROCESSES: u32 = 2;
const RECEIVE_WAIT_MILLISECONDS: u32 = 30_000;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum WaitStatus {
    Signaled,
    Abandoned,
    TimedOut,
}

pub fn current_process_id() -> u32 {
    unsafe { ffi::GetCurrentProcessId() }
}

pub fn current_process_handle_count() -> io::Result<u32> {
    let mut count = 0u32;
    if unsafe { ffi::GetProcessHandleCount(ffi::GetCurrentProcess(), &mut count) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(count)
}

pub fn current_process_gdi_object_count() -> u32 {
    unsafe { ffi::GetGuiResources(ffi::GetCurrentProcess(), ffi::GR_GDIOBJECTS) }
}

pub fn open_process(access: u32, pid: u32) -> io::Result<OwnedHandle> {
    let raw = unsafe { ffi::OpenProcess(access, 0, pid) };
    OwnedHandle::try_from_raw(raw).ok_or_else(io::Error::last_os_error)
}

pub fn query_full_image_name(process: &OwnedHandle) -> io::Result<PathBuf> {
    let mut buffer = vec![0u16; 32768];
    let mut length = buffer.len() as u32;
    if unsafe {
        ffi::QueryFullProcessImageNameW(process.as_raw(), 0, buffer.as_mut_ptr(), &mut length)
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(PathBuf::from(OsString::from_wide(
        &buffer[..length as usize],
    )))
}

pub fn query_process_image_name_lossy(pid: u32, max_chars: usize) -> Option<String> {
    let process = open_process(PROCESS_QUERY_LIMITED_INFORMATION, pid).ok()?;
    let mut buffer = vec![0u16; max_chars.max(260)];
    let mut length = buffer.len() as u32;
    let ok = unsafe {
        ffi::QueryFullProcessImageNameW(process.as_raw(), 0, buffer.as_mut_ptr(), &mut length)
    };
    if ok != 0 {
        Some(String::from_utf16_lossy(&buffer[..length as usize]))
    } else {
        None
    }
}

pub fn wait_handle(handle: &OwnedHandle, timeout_ms: u32) -> io::Result<WaitStatus> {
    match unsafe { ffi::WaitForSingleObject(handle.as_raw(), timeout_ms) } {
        ffi::WAIT_OBJECT_0 => Ok(WaitStatus::Signaled),
        ffi::WAIT_ABANDONED => Ok(WaitStatus::Abandoned),
        ffi::WAIT_FAILED => Err(io::Error::last_os_error()),
        _ => Ok(WaitStatus::TimedOut),
    }
}

/// A named kernel mutex prevents concurrent pollers from consuming the same queue.
pub fn instance() -> io::Result<OwnedHandle> {
    named_instance("Local\\QemuLightningGuestTools")
}

pub fn setup_instance() -> io::Result<OwnedHandle> {
    named_instance("Local\\QemuLightningGuestSetup")
}

fn named_instance(id: &str) -> io::Result<OwnedHandle> {
    let name = wide(id);
    unsafe {
        let handle = ffi::CreateMutexW(ptr::null_mut(), 0, name.as_ptr());
        let error = ffi::GetLastError();
        let Some(owned) = OwnedHandle::try_from_raw(handle) else {
            return Err(io::Error::from_raw_os_error(error as i32));
        };
        if error == ffi::ERROR_ALREADY_EXISTS {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Qemu Guest Tools is already running in this session.",
            ));
        }
        Ok(owned)
    }
}

/// Create an anonymous named-free kernel mutex (used in handle-leak stress tests).
#[cfg(test)]
pub fn create_anonymous_mutex() -> io::Result<OwnedHandle> {
    let raw = unsafe { ffi::CreateMutexW(ptr::null_mut(), 0, ptr::null()) };
    OwnedHandle::try_from_raw(raw).ok_or_else(io::Error::last_os_error)
}

/// The kernel closes this non-inherited job when the helper exits, including crashes.
pub fn capture_job(child: &std::process::Child) -> io::Result<OwnedHandle> {
    unsafe {
        let handle = ffi::CreateJobObjectW(ptr::null_mut(), ptr::null());
        let Some(job) = OwnedHandle::try_from_raw(handle) else {
            return Err(io::Error::last_os_error());
        };
        let mut limits = ffi::ExtendedLimits::default();
        limits.basic.flags = JOB_KILL_ON_CLOSE;
        if ffi::SetInformationJobObject(
            job.as_raw(),
            JOB_EXTENDED_LIMIT_INFORMATION,
            &mut limits as *mut _ as ffi::Handle,
            std::mem::size_of_val(&limits) as u32,
        ) == 0
            || ffi::AssignProcessToJobObject(job.as_raw(), child.as_raw_handle()) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }
}

/// Wait for a child or test process to exit before asserting cleanup.
#[cfg(test)]
pub fn wait_process(id: u32) -> io::Result<()> {
    const WAIT_MS: u32 = 30_000;
    let process = match open_process(PROCESS_SYNCHRONIZE, id) {
        Ok(handle) => handle,
        Err(error) if error.raw_os_error() == Some(ffi::ERROR_INVALID_PARAMETER) => return Ok(()),
        Err(error) => return Err(error),
    };
    if wait_handle(&process, WAIT_MS)? != WaitStatus::Signaled {
        return Err(io::Error::other("Setup is still running; retry uninstall."));
    }
    Ok(())
}

/// Reject a legacy poller in any Windows session before an explicit CLI download.
/// Legacy helpers predate the bridge-wide mutex, so do not assume they participate.
pub fn require_no_other_transfer_helpers() -> io::Result<()> {
    unsafe {
        let raw_snapshot = ffi::CreateToolhelp32Snapshot(SNAPSHOT_PROCESSES, 0);
        let Some(snapshot) = OwnedHandle::try_from_non_invalid(raw_snapshot) else {
            return Err(io::Error::last_os_error());
        };
        let mut entry: ffi::ProcessEntryW = std::mem::zeroed();
        entry.size = std::mem::size_of::<ffi::ProcessEntryW>() as u32;
        let mut available = ffi::Process32FirstW(snapshot.as_raw(), &mut entry);
        if available == 0 {
            return Err(io::Error::last_os_error());
        }
        let my_pid = std::process::id();
        while available != 0 {
            let name = from_wide_nul(&entry.name);
            if entry.process != my_pid && name.eq_ignore_ascii_case("QemuTransfers.exe") {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "Stop QemuTransfers.exe in every Windows session before --receive-once; --send can run alongside it.",
                ));
            }
            available = ffi::Process32NextW(snapshot.as_raw(), &mut entry);
        }
        let error = ffi::GetLastError();
        if error != ffi::ERROR_NO_MORE_FILES {
            return Err(io::Error::from_raw_os_error(error as i32));
        }
    }
    Ok(())
}

pub struct ReceiveGuard(OwnedHandle);

impl Drop for ReceiveGuard {
    fn drop(&mut self) {
        // Constructed only after the calling thread acquired the mutex, and
        // released on that same receive thread before closing the handle.
        unsafe {
            ffi::ReleaseMutex(self.0.as_raw());
        }
    }
}

/// Serialize upgraded pollers across user/service sessions without exposing the token.
/// Access denial is a transfer failure, never permission to run a second receiver.
pub fn receive_guard(endpoint: &str) -> io::Result<ReceiveGuard> {
    let endpoint: std::net::SocketAddr = endpoint
        .parse()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "Invalid receiver endpoint"))?;
    // Numeric endpoint text contains no underscores or object path separators;
    // replacing colons is unambiguous and keeps the capability token private.
    let identity = endpoint.to_string().replace(':', "_");
    let name = wide(&format!("Global\\QemuLightningReceive-{identity}"));

    let mutex_raw = unsafe { ffi::CreateMutexW(ptr::null_mut(), 0, name.as_ptr()) };
    let Some(mutex) = OwnedHandle::try_from_raw(mutex_raw) else {
        return Err(io::Error::last_os_error());
    };
    match wait_handle(&mutex, RECEIVE_WAIT_MILLISECONDS)? {
        WaitStatus::Signaled | WaitStatus::Abandoned => Ok(ReceiveGuard(mutex)),
        WaitStatus::TimedOut => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "Another guest transfer receiver is active",
        )),
    }
}
