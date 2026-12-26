//! Module: lightning.guest_packages.guest_setup
//! Purpose: Pure-Rust replacement for `guest/setup.cpp` (`GuestPackageSetup.exe`).
//! Created: 2026-12-25
//! Architecture: Preflights `setup.ini` against native OS/architecture, verifies SHA-256
//! payloads & baseline hashes, snapshots recovery state, stages reboot-delayed replacements,
//! binds drivers via `newdev.dll`/`SetupCopyOEMInfW`, and manages bounded reboot resume/rollback.

use core::ffi::c_void;
use core::ptr;
use std::path::{Path, PathBuf};

use lightning_protocol::sha256;

use crate::guest_ffi::*;
use crate::guest_plan::{
    digest_file_hex, is_valid_component, normalize_image_path, parse_command_mode,
    parse_ini_number, safe_relative_guest_path, BundleState, CommandMode, EmbeddedBundle,
    GuestDriver, GuestFile, GuestPlan, IniStore, MAX_GUEST_FILES, MAX_GUEST_PACKAGES,
};
use crate::guest_recovery::{enable_privilege, parents_safe, verified_copy, Recovery};

pub const REBOOT_EXIT: i32 = 3010;

fn report(text: &str) {
    let msg = format!("GUEST_PACKAGES {text}\n");
    unsafe {
        sys::OutputDebugStringW(to_wide(&msg).as_ptr());
    }
}

fn msg_box(text: &str, title: &str, flags: UINT) -> i32 {
    unsafe { sys::MessageBoxW(ptr::null_mut(), to_wide(text).as_ptr(), to_wide(title).as_ptr(), flags) }
}

fn ensure_dir_no_reparse(path: &str) -> bool {
    if path.len() < 3 {
        return false;
    }
    let bytes = path.as_bytes();
    for i in 3..=bytes.len() {
        if i != bytes.len() && bytes[i] != b'\\' {
            continue;
        }
        let part = &path[..i];
        let wp = to_wide(part);
        let attrs = unsafe { sys::GetFileAttributesW(wp.as_ptr()) };
        if attrs == INVALID_FILE_ATTRIBUTES {
            if unsafe { sys::CreateDirectoryW(wp.as_ptr(), ptr::null_mut()) } == 0 {
                return false;
            }
        } else if (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0
            || (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0
        {
            return false;
        }
    }
    true
}

fn boot_time() -> u64 {
    unsafe {
        type PfnNtQuerySystemInformation =
            unsafe extern "system" fn(ULONG, *mut c_void, ULONG, *mut ULONG) -> i32;
        let ntdll = sys::GetModuleHandleW(to_wide("ntdll.dll").as_ptr());
        if ntdll.is_null() {
            return 0;
        }
        let p = sys::GetProcAddress(ntdll, c"NtQuerySystemInformation".as_ptr());
        if p.is_null() {
            return 0;
        }
        let query: PfnNtQuerySystemInformation = core::mem::transmute(p);
        let mut times = SYSTEM_TIMEOFDAY_INFORMATION::default();
        if query(
            3,
            &mut times as *mut _ as *mut c_void,
            core::mem::size_of::<SYSTEM_TIMEOFDAY_INFORMATION>() as ULONG,
            ptr::null_mut(),
        ) >= 0
        {
            times.BootTime as u64
        } else {
            0
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct DeviceState {
    valid: bool,
    found: bool,
    started: bool,
}

fn query_device_state(id: &str, expected_inf_sha: &str) -> DeviceState {
    let mut state = DeviceState {
        valid: true,
        found: false,
        started: true,
    };
    unsafe {
        let devices = sys::SetupDiGetClassDevsW(
            ptr::null(),
            ptr::null(),
            ptr::null_mut(),
            DIGCF_ALLCLASSES | DIGCF_PRESENT,
        );
        if devices == INVALID_HANDLE_VALUE {
            state.valid = false;
            return state;
        }
        for i in 0u32.. {
            let mut dev = SP_DEVINFO_DATA {
                cbSize: core::mem::size_of::<SP_DEVINFO_DATA>() as DWORD,
                ..Default::default()
            };
            if sys::SetupDiEnumDeviceInfo(devices, i, &mut dev) == 0 {
                state.valid = sys::GetLastError() as i32 == ERROR_NO_MORE_ITEMS;
                break;
            }
            let mut values = [0u16; 4096];
            let (mut vt, mut needed) = (0u32, 0u32);
            if sys::SetupDiGetDeviceRegistryPropertyW(
                devices,
                &mut dev,
                SPDRP_HARDWAREID,
                &mut vt,
                values.as_mut_ptr() as *mut BYTE,
                (values.len() * 2) as DWORD,
                &mut needed,
            ) == 0
            {
                if sys::GetLastError() as i32 == ERROR_INSUFFICIENT_BUFFER {
                    state.valid = false;
                    break;
                }
                continue;
            }
            let words = needed as usize / 2;
            if vt != 7 || needed as usize > values.len() * 2 {
                state.valid = false;
                break;
            }
            let matched = values[..words]
                .split(|&w| w == 0)
                .filter(|s| !s.is_empty())
                .map(String::from_utf16_lossy)
                .any(|v| v.eq_ignore_ascii_case(id));
            if !matched {
                continue;
            }
            state.found = true;
            let (mut status, mut problem) = (0u32, 0u32);
            let mut query = sys::CM_Get_DevNode_Status(&mut status, &mut problem, dev.DevInst, 0);
            let mut binding_ok = expected_inf_sha.is_empty();
            if !expected_inf_sha.is_empty() {
                let key = sys::SetupDiOpenDevRegKey(
                    devices,
                    &mut dev,
                    DICS_FLAG_GLOBAL,
                    0,
                    DIREG_DRV,
                    KEY_QUERY_VALUE,
                );
                if key != INVALID_HANDLE_VALUE {
                    let mut inf_name = [0u16; 260];
                    let (mut itype, mut bytes) = (0u32, (inf_name.len() * 2) as DWORD);
                    let read = sys::RegQueryValueExW(
                        key,
                        to_wide("InfPath").as_ptr(),
                        ptr::null_mut(),
                        &mut itype,
                        inf_name.as_mut_ptr() as *mut BYTE,
                        &mut bytes,
                    );
                    sys::RegCloseKey(key);
                    if read == ERROR_SUCCESS && itype == REG_SZ && bytes >= 2 && (bytes & 1) == 0 {
                        let name = from_wide_nul(&inf_name[..(bytes as usize / 2)]);
                        let mut sysdir = [0u16; 260];
                        let slen = sys::GetWindowsDirectoryW(sysdir.as_mut_ptr(), sysdir.len() as UINT);
                        if !name.is_empty()
                            && !name.contains(['\\', '/', ':'])
                            && slen > 0
                            && (slen as usize) < sysdir.len()
                        {
                            let full = format!("{}\\inf\\{name}", from_wide_nul(&sysdir[..slen as usize]));
                            binding_ok =
                                digest_file_hex(Path::new(&full)).as_deref() == Some(expected_inf_sha);
                        }
                    }
                }
                if binding_ok
                    && query == CR_SUCCESS
                    && (status & DN_STARTED) != 0
                    && problem == CM_PROB_NOT_CONFIGURED
                    && sys::CM_Set_DevNode_Problem(dev.DevInst, 0, 0) == CR_SUCCESS
                {
                    sys::CM_Reenumerate_DevNode(dev.DevInst, CM_REENUMERATE_SYNCHRONOUS);
                    query = sys::CM_Get_DevNode_Status(&mut status, &mut problem, dev.DevInst, 0);
                }
            }
            state.started = state.started
                && query == CR_SUCCESS
                && binding_ok
                && (status & DN_STARTED) != 0
                && problem == 0;
        }
        sys::SetupDiDestroyDeviceInfoList(devices);
    }
    state
}

fn resume_after_reboot(cache: &str, boot: u64, passes: u32) -> bool {
    let journal_path = PathBuf::from(format!("{cache}\\state.ini"));
    let mut journal = IniStore::load(&journal_path);
    let count = parse_ini_number(&journal.get("state", "restart_count"));
    let count = if journal.get("state", "restart_count").is_empty() {
        0
    } else {
        count
    };
    if boot == 0 || count >= 3 {
        return false;
    }
    journal.set("state", "pending_boot", &boot.to_string());
    journal.set("state", "passes", &passes.to_string());
    journal.set("state", "restart_count", &(count + 1).to_string());
    if journal.save(&journal_path).is_err() {
        return false;
    }
    let Some(plan_hash) = digest_file_hex(Path::new(&format!("{cache}\\setup.ini"))) else {
        return false;
    };
    let command = format!("\"{cache}\\GuestPackageSetup.exe\" --resume");
    let value_name = format!("QemuGuestPackages-{plan_hash}");
    unsafe {
        let mut key: HKEY = ptr::null_mut();
        let st = sys::RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            to_wide("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\RunOnce").as_ptr(),
            0,
            ptr::null_mut(),
            0,
            KEY_SET_VALUE,
            ptr::null_mut(),
            &mut key,
            ptr::null_mut(),
        );
        if st != ERROR_SUCCESS {
            return false;
        }
        let wcmd = to_wide(&command);
        let bytes: Vec<u8> = wcmd.iter().flat_map(|w| w.to_le_bytes()).collect();
        let saved = sys::RegSetValueExW(
            key,
            to_wide(&value_name).as_ptr(),
            0,
            REG_SZ,
            bytes.as_ptr(),
            bytes.len() as DWORD,
        );
        sys::RegCloseKey(key);
        saved == ERROR_SUCCESS
    }
}

fn begin_rollback(cache: &str) -> bool {
    let journal_path = PathBuf::from(format!("{cache}\\state.ini"));
    let mut journal = IniStore::load(&journal_path);
    journal.set("state", "restart_count", "0");
    journal.set("state", "recovery", "rollback");
    journal.save(&journal_path).is_ok()
}

struct GuestSetup {
    ini_path: String,
    windows: String,
    root: String,
}

impl GuestSetup {
    fn verify_boot_service(&self, file: &GuestFile, original_start: DWORD) -> bool {
        if file.boot_service.is_empty() {
            return true;
        }
        if !file.reboot || file.boot_service.len() > 96 || !is_valid_component(&file.boot_service) {
            return false;
        }
        let path = format!("SYSTEM\\CurrentControlSet\\Services\\{}", file.boot_service);
        unsafe {
            let mut key: HKEY = ptr::null_mut();
            if sys::RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                to_wide(&path).as_ptr(),
                0,
                KEY_QUERY_VALUE,
                &mut key,
            ) != ERROR_SUCCESS
            {
                return false;
            }
            let (mut start, mut kind, mut vt, mut bytes) = (99u32, 0u32, 0u32, 4u32);
            let mut ok = sys::RegQueryValueExW(
                key,
                to_wide("Start").as_ptr(),
                ptr::null_mut(),
                &mut vt,
                &mut start as *mut u32 as *mut BYTE,
                &mut bytes,
            ) == ERROR_SUCCESS
                && vt == REG_DWORD
                && bytes == 4
                && start == original_start;
            bytes = 4;
            ok = ok
                && sys::RegQueryValueExW(
                    key,
                    to_wide("Type").as_ptr(),
                    ptr::null_mut(),
                    &mut vt,
                    &mut kind as *mut u32 as *mut BYTE,
                    &mut bytes,
                ) == ERROR_SUCCESS
                && vt == REG_DWORD
                && bytes == 4
                && kind == SERVICE_KERNEL_DRIVER;
            let mut img = [0u16; 260];
            bytes = (img.len() * 2) as DWORD;
            ok = ok
                && sys::RegQueryValueExW(
                    key,
                    to_wide("ImagePath").as_ptr(),
                    ptr::null_mut(),
                    &mut vt,
                    img.as_mut_ptr() as *mut BYTE,
                    &mut bytes,
                ) == ERROR_SUCCESS
                && (vt == REG_SZ || vt == REG_EXPAND_SZ)
                && bytes >= 2
                && (bytes as usize) <= img.len() * 2;
            let mut modified = FILETIME::default();
            ok = ok
                && sys::RegQueryInfoKeyW(
                    key,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    &mut modified,
                ) == ERROR_SUCCESS;
            sys::RegCloseKey(key);
            let written = ((modified.dwHighDateTime as u64) << 32) | (modified.dwLowDateTime as u64);
            let expected = format!("{}\\{}", self.windows, file.destination).to_ascii_lowercase();
            if !ok
                || written == 0
                || written >= boot_time()
                || normalize_image_path(&from_wide_nul(&img[..(bytes as usize / 2)]), &self.windows)
                    != expected
            {
                return false;
            }
            if original_start != SERVICE_BOOT_START && original_start != SERVICE_SYSTEM_START {
                return original_start <= SERVICE_DISABLED;
            }

            type PfnNtQuerySystemInformation =
                unsafe extern "system" fn(ULONG, *mut c_void, ULONG, *mut ULONG) -> i32;
            let ntdll = sys::GetModuleHandleW(to_wide("ntdll.dll").as_ptr());
            let qptr = if ntdll.is_null() {
                ptr::null()
            } else {
                sys::GetProcAddress(ntdll, c"NtQuerySystemInformation".as_ptr())
            };
            if qptr.is_null() {
                return false;
            }
            let query: PfnNtQuerySystemInformation = core::mem::transmute(qptr);
            let mut buf = vec![0u8; 1024 * 1024];
            let mut returned = 0u32;
            let header = core::mem::align_of::<RTL_PROCESS_MODULE_INFORMATION>().max(4);
            if query(11, buf.as_mut_ptr() as *mut c_void, buf.len() as ULONG, &mut returned) < 0
                || (returned as usize) < header
                || (returned as usize) > buf.len()
            {
                return false;
            }
            let count = u32::from_le_bytes(buf[0..4].try_into().unwrap()) as usize;
            let entry_sz = core::mem::size_of::<RTL_PROCESS_MODULE_INFORMATION>();
            if count > (returned as usize - header) / entry_sz {
                return false;
            }
            let basename = file
                .destination
                .rsplit('\\')
                .next()
                .unwrap_or(&file.destination)
                .to_ascii_lowercase();
            let mut matches = 0u32;
            for i in 0..count {
                let m = ptr::read_unaligned(
                    buf.as_ptr().add(header + i * entry_sz) as *const RTL_PROCESS_MODULE_INFORMATION
                );
                let Some(nul) = m.FullPathName.iter().position(|&b| b == 0) else {
                    return false;
                };
                let full = String::from_utf8_lossy(&m.FullPathName[..nul]).to_ascii_lowercase();
                let sep = full.rfind('\\');
                let leaf = sep.map_or(full.as_str(), |pos| &full[pos + 1..]);
                if leaf != basename {
                    continue;
                }
                if sep.is_some() && normalize_image_path(&full, &self.windows) != expected {
                    return false;
                }
                matches += 1;
            }
            if matches == 1 {
                report(&format!("BootServiceVerified: {}", file.boot_service));
            }
            matches == 1
        }
    }

    fn inspect(&self, recovery: bool) -> Result<GuestPlan, &'static str> {
        let store = IniStore::load(Path::new(&self.ini_path));
        let expected_arch = if cfg!(target_pointer_width = "64") {
            "amd64"
        } else {
            "i386"
        };
        if parse_ini_number(&store.get("setup", "schema")) != 1
            || store.get("setup", "arch") != expected_arch
        {
            return Err("Unsupported setup plan or architecture.");
        }

        unsafe {
            let ntdll = sys::GetModuleHandleW(to_wide("ntdll.dll").as_ptr());
            if !ntdll.is_null()
                && !sys::GetProcAddress(ntdll, c"wine_get_version".as_ptr()).is_null()
            {
                return Err("Guest packages require a native operating system.");
            }
            let mut product = String::new();
            let mut key: HKEY = ptr::null_mut();
            if sys::RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                to_wide("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion").as_ptr(),
                0,
                KEY_QUERY_VALUE,
                &mut key,
            ) == ERROR_SUCCESS
            {
                let mut buf = [0u16; 256];
                let (mut bytes, mut vt) = ((buf.len() * 2) as DWORD, 0u32);
                if sys::RegQueryValueExW(
                    key,
                    to_wide("ProductName").as_ptr(),
                    ptr::null_mut(),
                    &mut vt,
                    buf.as_mut_ptr() as *mut BYTE,
                    &mut bytes,
                ) == ERROR_SUCCESS
                {
                    product = from_wide_nul(&buf);
                }
                sys::RegCloseKey(key);
            }
            let is_reactos = product.contains("ReactOS");
            if store.get("setup", "os") != if is_reactos { "reactos" } else { "windows" } {
                return Err("This package plan targets a different guest operating system.");
            }
            let k32 = sys::GetModuleHandleW(to_wide("kernel32.dll").as_ptr());
            if !k32.is_null() {
                let wow_ptr = sys::GetProcAddress(k32, c"IsWow64Process".as_ptr());
                if !wow_ptr.is_null() {
                    let is_wow: unsafe extern "system" fn(HANDLE, *mut BOOL) -> BOOL =
                        core::mem::transmute(wow_ptr);
                    let mut wow: BOOL = 0;
                    if is_wow(sys::GetCurrentProcess(), &mut wow) != 0 && wow != 0 {
                        return Err("This backend is i386 only; no AMD64 package support is claimed.");
                    }
                }
            }
            let mut sys_info = SYSTEM_INFO::default();
            let native_ptr = if k32.is_null() {
                ptr::null()
            } else {
                sys::GetProcAddress(k32, c"GetNativeSystemInfo".as_ptr())
            };
            if !native_ptr.is_null() {
                let get_native: unsafe extern "system" fn(*mut SYSTEM_INFO) =
                    core::mem::transmute(native_ptr);
                get_native(&mut sys_info);
            } else {
                sys::GetSystemInfo(&mut sys_info);
            }
            let native_arch = if cfg!(target_pointer_width = "64") {
                PROCESSOR_ARCHITECTURE_AMD64
            } else {
                PROCESSOR_ARCHITECTURE_INTEL
            };
            if sys_info.wProcessorArchitecture != native_arch {
                return Err("The guest kernel architecture does not match this setup backend.");
            }
        }

        let pkg_count = parse_ini_number(&store.get("setup", "packages")) as usize;
        if pkg_count == 0 || pkg_count > MAX_GUEST_PACKAGES {
            return Err("Invalid package count.");
        }
        let mut plan = GuestPlan::default();
        for p in 0..pkg_count {
            let psec = format!("package{p}");
            let files = parse_ini_number(&store.get(&psec, "files")) as usize;
            let drivers = parse_ini_number(&store.get(&psec, "drivers")) as usize;
            if files == 0 || files > MAX_GUEST_FILES || drivers > MAX_GUEST_FILES {
                return Err("Invalid component count.");
            }
            for i in 0..files {
                let fsec = format!("file{p}_{i}");
                let prev_raw = store.get(&fsec, "previous");
                let previous: Vec<String> = if prev_raw.is_empty() {
                    Vec::new()
                } else {
                    prev_raw.split(',').map(str::to_owned).collect()
                };
                let f = GuestFile {
                    source: store.get(&fsec, "source"),
                    hash: store.get(&fsec, "sha256"),
                    destination: store.get(&fsec, "destination"),
                    previous,
                    reboot: store.get(&fsec, "reboot") == "1",
                    boot_service: store.get(&fsec, "boot_service"),
                };
                if !safe_relative_guest_path(&f.source)
                    || !sha256::is_valid_hex(&f.hash)
                    || (!f.destination.is_empty() && !safe_relative_guest_path(&f.destination))
                    || !f.previous.iter().all(|h| sha256::is_valid_hex(h))
                    || (f.reboot && f.previous.is_empty())
                {
                    return Err("Unsafe payload metadata.");
                }
                let src_full = format!("{}\\{}", self.root, f.source);
                if !parents_safe(&src_full)
                    || digest_file_hex(Path::new(&src_full)).as_deref() != Some(f.hash.as_str())
                {
                    return Err("A package payload changed or is unavailable.");
                }
                if !f.destination.is_empty() {
                    let target = format!("{}\\{}", self.windows, f.destination);
                    if !parents_safe(&target) {
                        return Err("A guest destination is redirected.");
                    }
                    let current = digest_file_hex(Path::new(&target));
                    if current.is_none()
                        && unsafe { sys::GetFileAttributesW(to_wide(&target).as_ptr()) }
                            != INVALID_FILE_ATTRIBUTES
                    {
                        return Err("Cannot read an existing guest file.");
                    }
                    if let Some(cur) = current {
                        if cur != f.hash && !f.previous.iter().any(|p| p == &cur) {
                            return Err("An existing guest file is not an approved replacement baseline.");
                        }
                    }
                }
                if !recovery && !self.verify_boot_service(&f, SERVICE_BOOT_START) {
                    return Err("A required boot driver does not match the actual loaded module and service configuration.");
                }
                plan.files.push(f);
            }
            for i in 0..drivers {
                let dsec = format!("driver{p}_{i}");
                let inf = store.get(&dsec, "inf");
                let ids_raw = store.get(&dsec, "hardware_ids");
                let ids: Vec<String> = if ids_raw.is_empty() {
                    Vec::new()
                } else {
                    ids_raw.split('|').map(str::to_owned).collect()
                };
                if !safe_relative_guest_path(&inf)
                    || ids.is_empty()
                    || !plan.files.iter().any(|f| f.source == inf)
                {
                    return Err("Driver INF is not a verified payload.");
                }
                plan.drivers.push(GuestDriver { inf, ids });
            }
        }
        report(&format!(
            "PreflightVerified files={} drivers={}",
            plan.files.len(),
            plan.drivers.len()
        ));
        Ok(plan)
    }

    fn apply(&mut self, plan: &GuestPlan) -> (i32, Option<&'static str>) {
        if unsafe { sys::IsUserAnAdmin() } == 0 {
            return (1, Some("Run guest package setup as an administrator."));
        }
        let Some(identity) = digest_file_hex(Path::new(&self.ini_path)) else {
            return (1, Some("Cannot create a package recovery directory."));
        };
        let cache = format!("{}\\QemuLightning\\GuestPackages\\{identity}", self.windows);
        if !sha256::is_valid_hex(&identity) || !ensure_dir_no_reparse(&cache) {
            return (1, Some("Cannot create a package recovery directory."));
        }

        if self.root != cache {
            for f in &plan.files {
                let target = format!("{cache}\\{}", f.source);
                if target.len() >= 260 {
                    return (1, Some("A package path exceeds the supported guest path length."));
                }
                let parent = target.rsplit_once('\\').map_or("", |(p, _)| p);
                if !ensure_dir_no_reparse(parent)
                    || !verified_copy(&format!("{}\\{}", self.root, f.source), &target, &f.hash)
                {
                    return (1, Some("Cannot preserve a verified payload for reboot recovery."));
                }
            }
            let mut mod_buf = [0u16; 260];
            unsafe {
                sys::GetModuleFileNameW(ptr::null_mut(), mod_buf.as_mut_ptr(), mod_buf.len() as DWORD);
            }
            let self_exe = from_wide_nul(&mod_buf);
            let self_hash = digest_file_hex(Path::new(&self_exe)).unwrap_or_default();
            if !verified_copy(&self_exe, &format!("{cache}\\GuestPackageSetup.exe"), &self_hash)
                || !verified_copy(&self.ini_path, &format!("{cache}\\setup.ini"), &identity)
            {
                return (1, Some("Cannot preserve the setup backend and plan."));
            }
            self.root = cache.clone();
            self.ini_path = format!("{cache}\\setup.ini");
        }

        let journal_path = PathBuf::from(format!("{cache}\\state.ini"));
        let mut journal = IniStore::load(&journal_path);
        let mut transaction = Recovery::new(cache.clone(), self.windows.clone());
        if !transaction.prepare(plan, &self.root) {
            return (
                1,
                Some("Cannot preserve the original files, service keys and device bindings. No installation was started. Preserve the recovery directory."),
            );
        }

        let boot = boot_time();
        let pending_str = journal.get("state", "pending_boot");
        let mut mutated = !pending_str.is_empty() || journal.get("state", "mutation_started") == "1";

        let fail_tx = |tx: &mut Recovery, msg: &'static str, mutated: bool| -> (i32, Option<&'static str>) {
            if !mutated {
                return (1, Some(msg));
            }
            if tx.restore(plan, false) && begin_rollback(&cache) && resume_after_reboot(&cache, boot_time(), 2) {
                report("TransactionFailed; original state rollback queued");
                (REBOOT_EXIT, Some(msg))
            } else {
                report("TransactionFailed; offline recovery required; originals retained");
                (1, Some(msg))
            }
        };

        if !pending_str.is_empty() {
            let prior = pending_str.parse::<u64>().unwrap_or(0);
            if boot == 0 || boot <= prior {
                report("RebootStillRequired");
                return (REBOOT_EXIT, None);
            }
            for f in &plan.files {
                if f.reboot
                    && digest_file_hex(Path::new(&format!("{}\\{}", self.windows, f.destination)))
                        .as_deref()
                        != Some(f.hash.as_str())
                {
                    return fail_tx(
                        &mut transaction,
                        "The OS did not apply a queued replacement. Recovery files are preserved.",
                        mutated,
                    );
                }
            }
            let remaining = parse_ini_number(&journal.get("state", "passes"));
            if remaining == 2 {
                if !resume_after_reboot(&cache, boot, 1) {
                    return fail_tx(
                        &mut transaction,
                        "Cannot register the final compatibility reboot.",
                        mutated,
                    );
                }
                report("InstalledBytesObserved; final reboot required");
                return (REBOOT_EXIT, None);
            }
            if remaining != 1 {
                return fail_tx(&mut transaction, "Invalid reboot recovery state.", mutated);
            }
            journal.remove("state", "pending_boot");
            journal.set("state", "verified", "1");
            if journal.save(&journal_path).is_err() {
                return fail_tx(
                    &mut transaction,
                    "Cannot persist the observed reboot state.",
                    mutated,
                );
            }
            report("RebootVerified");
        }

        let mut reboot = false;
        let mut replacements = false;
        for (idx, f) in plan.files.iter().enumerate() {
            if f.destination.is_empty() {
                continue;
            }
            let target = format!("{}\\{}", self.windows, f.destination);
            let current = digest_file_hex(Path::new(&target)).unwrap_or_default();
            if current == f.hash {
                continue;
            }
            if unsafe { sys::GetFileAttributesW(to_wide(&target).as_ptr()) } != INVALID_FILE_ATTRIBUTES
                && !f.previous.iter().any(|p| p == &current)
            {
                return fail_tx(
                    &mut transaction,
                    "A guest file changed after preflight; it was not overwritten.",
                    mutated,
                );
            }
            let parent = target.rsplit_once('\\').map_or("", |(p, _)| p);
            if !ensure_dir_no_reparse(parent) {
                return fail_tx(&mut transaction, "Cannot prepare a guest destination.", mutated);
            }
            if !mutated {
                journal.set("state", "mutation_started", "1");
                if journal.save(&journal_path).is_err() {
                    return fail_tx(
                        &mut transaction,
                        "Cannot journal the start of system file mutation.",
                        mutated,
                    );
                }
                mutated = true;
            }
            let src_full = format!("{}\\{}", self.root, f.source);
            if f.reboot {
                if boot == 0 {
                    return fail_tx(
                        &mut transaction,
                        "Cannot establish the current boot identity.",
                        mutated,
                    );
                }
                let staged = format!("{cache}\\pending-{idx}");
                let ok = unsafe {
                    sys::CopyFileW(to_wide(&src_full).as_ptr(), to_wide(&staged).as_ptr(), 0) != 0
                        && sys::MoveFileExW(
                            to_wide(&staged).as_ptr(),
                            to_wide(&target).as_ptr(),
                            MOVEFILE_REPLACE_EXISTING | MOVEFILE_DELAY_UNTIL_REBOOT,
                        ) != 0
                };
                if !ok {
                    return fail_tx(
                        &mut transaction,
                        "The guest cannot schedule this OS replacement safely.",
                        mutated,
                    );
                }
                reboot = true;
                replacements = true;
            } else {
                let ok = unsafe {
                    sys::CopyFileW(to_wide(&src_full).as_ptr(), to_wide(&target).as_ptr(), 0) != 0
                } && digest_file_hex(Path::new(&target)).as_deref() == Some(f.hash.as_str());
                if !ok {
                    return fail_tx(
                        &mut transaction,
                        "Installing a guest payload failed; recovery files are preserved.",
                        mutated,
                    );
                }
            }
        }

        let core_deps = plan.files.iter().any(|f| f.reboot);
        if reboot || (core_deps && journal.get("state", "verified") != "1") {
            if !resume_after_reboot(&cache, boot, if replacements { 2 } else { 1 }) {
                return fail_tx(
                    &mut transaction,
                    "Cannot register reboot recovery; preserved setup remains in the recovery directory.",
                    mutated,
                );
            }
            report("RebootRequired");
            return (REBOOT_EXIT, None);
        }

        if !mutated {
            journal.set("state", "mutation_started", "1");
            mutated = true;
        }
        journal.set("state", "phase", "binding");
        if journal.save(&journal_path).is_err() {
            return fail_tx(
                &mut transaction,
                "Cannot journal device binding; no new binding was changed.",
                mutated,
            );
        }

        type PfnUpdateDriver =
            unsafe extern "system" fn(HWND, *const WCHAR, *const WCHAR, DWORD, *mut BOOL) -> BOOL;
        let newdev = unsafe { sys::LoadLibraryW(to_wide("newdev.dll").as_ptr()) };
        let update_fn: Option<PfnUpdateDriver> = if newdev.is_null() {
            None
        } else {
            let p = unsafe {
                sys::GetProcAddress(newdev, c"UpdateDriverForPlugAndPlayDevicesW".as_ptr())
            };
            if p.is_null() {
                None
            } else {
                Some(unsafe { core::mem::transmute(p) })
            }
        };

        for d in &plan.drivers {
            let inf = format!("{}\\{}", self.root, d.inf);
            let mut installed = [0u16; 260];
            let mut req = 0u32;
            let copied = unsafe {
                sys::SetupCopyOEMInfW(
                    to_wide(&inf).as_ptr(),
                    ptr::null(),
                    SPOST_NONE,
                    SP_COPY_NOOVERWRITE,
                    installed.as_mut_ptr(),
                    installed.len() as DWORD,
                    &mut req,
                    ptr::null_mut(),
                ) != 0
                    || sys::GetLastError() as i32 == ERROR_FILE_EXISTS
            };
            if !copied {
                if !newdev.is_null() {
                    unsafe { sys::FreeLibrary(newdev) };
                }
                return fail_tx(
                    &mut transaction,
                    "The guest could not stage a verified driver INF.",
                    mutated,
                );
            }
            report("DriverInfStaged");
            let inf_hash = digest_file_hex(Path::new(&inf)).unwrap_or_default();
            for id in &d.ids {
                let before = query_device_state(id, "");
                if !before.valid {
                    if !newdev.is_null() {
                        unsafe { sys::FreeLibrary(newdev) };
                    }
                    return fail_tx(
                        &mut transaction,
                        "Cannot inspect guest PnP devices reliably.",
                        mutated,
                    );
                }
                if !before.found {
                    report("DriverWaitingForDevice");
                    continue;
                }
                let mut restart: BOOL = 0;
                let bound = update_fn.is_some_and(|f| unsafe {
                    f(
                        ptr::null_mut(),
                        to_wide(id).as_ptr(),
                        to_wide(&inf).as_ptr(),
                        0,
                        &mut restart,
                    ) != 0
                });
                if !bound {
                    if !newdev.is_null() {
                        unsafe { sys::FreeLibrary(newdev) };
                    }
                    return fail_tx(
                        &mut transaction,
                        "Driver binding failed. Originals and recovery state are preserved.",
                        mutated,
                    );
                }
                if restart != 0 {
                    reboot = true;
                } else {
                    let began = unsafe { sys::GetTickCount() };
                    let mut current;
                    loop {
                        current = query_device_state(id, &inf_hash);
                        if current.valid && current.found && current.started {
                            break;
                        }
                        unsafe { sys::Sleep(100) };
                        if unsafe { sys::GetTickCount() }.wrapping_sub(began) >= 5000 {
                            break;
                        }
                    }
                    if !current.valid || !current.found || !current.started {
                        if !newdev.is_null() {
                            unsafe { sys::FreeLibrary(newdev) };
                        }
                        return fail_tx(
                            &mut transaction,
                            "The driver did not start successfully. Recovery state is preserved.",
                            mutated,
                        );
                    }
                    report("DriverStartedVerified");
                }
                report("DriverBindingAccepted");
            }
        }
        if !newdev.is_null() {
            unsafe { sys::FreeLibrary(newdev) };
        }
        if reboot && !resume_after_reboot(&cache, boot, 1) {
            return fail_tx(
                &mut transaction,
                "A driver requires reboot but automatic resume could not be registered.",
                mutated,
            );
        }
        journal.set("state", "phase", if reboot { "awaiting_restart" } else { "committed" });
        if journal.save(&journal_path).is_err() {
            return fail_tx(&mut transaction, "Cannot commit the final package journal.", mutated);
        }
        report(if reboot {
            "DriverRestartRequired"
        } else {
            "PreparationComplete"
        });
        (if reboot { REBOOT_EXIT } else { 0 }, None)
    }
}

/// Main entrypoint for `GuestPackageSetup.exe` (both interactive and CLI modes).
pub fn run_setup(args: &[String]) -> i32 {
    let mut path_buf = [0u16; 260];
    unsafe {
        sys::GetModuleFileNameW(ptr::null_mut(), path_buf.as_mut_ptr(), path_buf.len() as DWORD);
    }
    let exe_str = from_wide_nul(&path_buf);
    let mut root = exe_str
        .rsplit_once('\\')
        .map(|(p, _)| p.to_owned())
        .unwrap_or_default();

    let mut bundle = EmbeddedBundle::new();
    let embedded = if exe_str.is_empty() {
        BundleState::Absent
    } else {
        bundle.unpack(Path::new(&exe_str))
    };
    if embedded == BundleState::Invalid {
        report("Failed: Embedded package is damaged or unsafe.");
        if args.is_empty() {
            msg_box(
                "The embedded package is damaged or unsafe. Obtain the complete installer again.",
                "Guest Package Setup",
                MB_ICONERROR,
            );
        }
        return 1;
    }
    if embedded == BundleState::Ready {
        if let Some(r) = bundle.root() {
            root = r.to_string_lossy().into_owned();
        }
        report("EmbeddedBundleVerified");
    }

    let ini_path = format!("{root}\\setup.ini");
    let mode = match parse_command_mode(args) {
        Ok(m) => m,
        Err(msg) => {
            report(&format!("Failed: {msg}"));
            return 1;
        }
    };

    if mode == CommandMode::Extract {
        if embedded != BundleState::Ready {
            report("ExtractFailed: this executable has no embedded package");
            return 1;
        }
        let title = to_wide("Choose a parent folder for the verified package files.");
        let mut bi = BROWSEINFOW {
            lpszTitle: title.as_ptr(),
            ulFlags: BIF_RETURNONLYFSDIRS,
            ..Default::default()
        };
        let mut parent = [0u16; 260];
        let chosen = unsafe {
            let pidl = sys::SHBrowseForFolderW(&mut bi);
            let ok = !pidl.is_null() && sys::SHGetPathFromIDListW(pidl, parent.as_mut_ptr()) != 0;
            if !pidl.is_null() {
                sys::ILFree(pidl);
            }
            ok
        };
        if !chosen {
            return 1;
        }
        let hash = digest_file_hex(Path::new(&ini_path)).unwrap_or_default();
        let output = format!("{}\\GuestPackage-{hash}", from_wide_nul(&parent));
        let ok = bundle.export_files(Path::new(&output));
        let ok_msg = format!("Verified package files were copied to:\n{output}");
        msg_box(
            if ok {
                &ok_msg
            } else {
                "Export could not finish. Existing folders are never replaced; choose a new parent folder."
            },
            "Guest Package Export",
            if ok { MB_ICONINFORMATION } else { MB_ICONERROR },
        );
        return if ok { 0 } else { 1 };
    }

    let mut win_buf = [0u16; 260];
    unsafe {
        sys::GetWindowsDirectoryW(win_buf.as_mut_ptr(), win_buf.len() as UINT);
    }
    let windows = from_wide_nul(&win_buf);
    let mut setup = GuestSetup {
        ini_path: ini_path.clone(),
        windows: windows.clone(),
        root,
    };

    let plan = match setup.inspect(matches!(mode, CommandMode::Rollback | CommandMode::Remove)) {
        Ok(p) => p,
        Err(msg) => {
            report(&format!("Failed: {msg}"));
            if !matches!(mode, CommandMode::Check | CommandMode::Install) {
                msg_box(msg, "Qemu Guest Packages", MB_ICONERROR);
            }
            return 1;
        }
    };
    if mode == CommandMode::Check {
        report("CheckPassed; no system changes");
        return 0;
    }

    let plan_hash = digest_file_hex(Path::new(&ini_path)).unwrap_or_default();
    let cache = format!("{windows}\\QemuLightning\\GuestPackages\\{plan_hash}");
    let journal_path = PathBuf::from(format!("{cache}\\state.ini"));
    let mut journal = IniStore::load(&journal_path);

    if mode == CommandMode::Resume && journal.get("state", "recovery") == "rollback" {
        let boot = boot_time();
        let prior = journal
            .get("state", "pending_boot")
            .parse::<u64>()
            .unwrap_or(0);
        if unsafe { sys::IsUserAnAdmin() } == 0 || boot == 0 || boot <= prior {
            report("RollbackRestartStillRequired");
            return REBOOT_EXIT;
        }
        let tx = Recovery::new(cache.clone(), windows.clone());
        if !tx.original_files(&plan) {
            report("RollbackFailed: original bytes not restored; backups preserved");
            return 1;
        }
        let passes = parse_ini_number(&journal.get("state", "passes"));
        if passes == 2 {
            if !resume_after_reboot(&cache, boot, 1) {
                return 1;
            }
            report("RollbackBytesObserved; final restart required");
            return REBOOT_EXIT;
        }
        if passes != 1
            || !plan.files.iter().all(|f| {
                f.boot_service.is_empty()
                    || setup.verify_boot_service(f, tx.original_start(&f.boot_service))
            })
            || !tx.finish_bindings()
        {
            report("RollbackFailed: original service state/bindings not verified");
            return 1;
        }
        journal.set("state", "recovery", "complete");
        journal.set("state", "phase", "rollback_committed");
        if journal.save(&journal_path).is_err() {
            report("RollbackFailed: original state restored but completion journal not saved");
            return 1;
        }
        report("RollbackComplete; original bytes loaded after observed restarts");
        return 0;
    }

    if matches!(mode, CommandMode::Rollback | CommandMode::Remove) {
        let is_rollback = mode == CommandMode::Rollback;
        let prompt = if is_rollback {
            "Restore the saved driver/service configuration and queue original files for restart? Recovery backups are retained."
        } else {
            "Stop and remove only this plan's device bindings? Shared files and recovery backups are retained."
        };
        if unsafe { sys::IsUserAnAdmin() } == 0
            || msg_box(prompt, "Guest Package Recovery", MB_YESNO | MB_ICONQUESTION) != IDYES
        {
            return 1;
        }
        let mut tx = Recovery::new(cache.clone(), windows.clone());
        if !tx.restore(&plan, !is_rollback) {
            report("RecoveryFailed; originals retained for offline recovery");
            msg_box(
                "Recovery could not finish. A boot/storage controller may be in use. Do not delete recovery backups. Use the saved image or offline recovery.",
                "Guest Package Recovery",
                MB_ICONERROR,
            );
            return 1;
        }
        if is_rollback && (!begin_rollback(&cache) || !resume_after_reboot(&cache, boot_time(), 2))
        {
            report("RollbackResumeFailed; originals and recovery executable preserved");
            return 1;
        }
        report(if is_rollback {
            "RollbackQueued; restart required"
        } else {
            "BindingsRemoved; shared files preserved"
        });
        msg_box(
            "Recovery was prepared. Restart ReactOS before using the device.",
            "Guest Package Recovery",
            MB_ICONINFORMATION,
        );
        return REBOOT_EXIT;
    }

    let quiet = mode == CommandMode::Install;
    if mode == CommandMode::Interactive
        && msg_box(
            "Prepare the selected guest packages and their dependencies? Original replaced files are preserved. OS compatibility updates may require a restart. This does not assign any host hardware.",
            "Qemu Guest Packages",
            MB_YESNO | MB_ICONQUESTION,
        ) != IDYES
    {
        return 0;
    }

    let (code, err_msg) = setup.apply(&plan);
    if code == REBOOT_EXIT {
        if !quiet
            && msg_box(
                "A restart is required. Setup resumes at the next administrator sign-in. Restart the guest now?",
                "Qemu Guest Packages",
                MB_YESNO | MB_ICONQUESTION,
            ) == IDYES
        {
            let granted = enable_privilege("SeShutdownPrivilege");
            let rebooted = granted
                && unsafe {
                    sys::ExitWindowsEx(
                        EWX_REBOOT,
                        SHTDN_REASON_MAJOR_APPLICATION | SHTDN_REASON_FLAG_PLANNED,
                    ) != 0
                };
            if !rebooted {
                msg_box(
                    "Automatic restart was unavailable. Restart the guest normally; recovery state is preserved.",
                    "Qemu Guest Packages",
                    MB_ICONINFORMATION,
                );
            }
        }
    } else if code != 0 {
        let msg = err_msg.unwrap_or("Guest package setup failed.");
        report(&format!(
            "Failed: {msg} Win32={}",
            unsafe { sys::GetLastError() }
        ));
        if !quiet {
            msg_box(msg, "Qemu Guest Packages", MB_ICONERROR);
        }
    } else if !quiet {
        msg_box(
            "Guest packages are prepared. Drivers without a matching device are staged for its next appearance. Preparation does not establish physical hardware qualification.",
            "Qemu Guest Packages",
            MB_ICONINFORMATION,
        );
    }
    code
}
