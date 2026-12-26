//! Module: lightning.guest_packages.guest_recovery
//! Purpose: Pure-Rust replacement for `guest/offline_hive.hpp` and `guest/recovery.hpp`.
//! Created: 2026-12-25
//! Architecture: Preserves exact file, service registry hive, and PnP binding state before
//! package mutation, and executes verified rollback/unbinding using genuine Win32/NT/SetupAPI calls.

use core::ptr;
use std::path::{Path, PathBuf};

use lightning_protocol::sha256;

use crate::guest_ffi::*;
use crate::guest_plan::{
    digest_file_hex, is_valid_component, is_valid_private_hive_mount, parse_ini_number, GuestPlan,
    IniStore, MAX_INI_NUMBER,
};

/// Enable a named Windows process token privilege (`SeBackupPrivilege`, `SeRestorePrivilege`, `SeShutdownPrivilege`).
pub fn enable_privilege(name: &str) -> bool {
    unsafe {
        let mut token: HANDLE = ptr::null_mut();
        if sys::OpenProcessToken(
            sys::GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        ) == 0
        {
            return false;
        }
        let mut tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: LUID::default(),
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        let mut ok =
            sys::LookupPrivilegeValueW(ptr::null(), to_wide(name).as_ptr(), &mut tp.Privileges[0].Luid)
                != 0;
        sys::SetLastError(ERROR_SUCCESS as DWORD);
        ok = ok
            && sys::AdjustTokenPrivileges(token, 0, &tp, 0, ptr::null_mut(), ptr::null_mut()) != 0
            && sys::GetLastError() == ERROR_SUCCESS as DWORD;
        sys::CloseHandle(token);
        ok
    }
}

/// Retire only a newly loaded private recovery hive after closing its handles.
/// Falls back to `ntdll!NtUnloadKey2(..., force=1)` when ReactOS retains KCB references.
pub fn unload_private_hive(mount: &str) -> i32 {
    if !is_valid_private_hive_mount(mount) {
        return ERROR_INVALID_PARAMETER;
    }
    unsafe {
        let normal = sys::RegUnLoadKeyW(HKEY_LOCAL_MACHINE, to_wide(mount).as_ptr());
        if normal != ERROR_ACCESS_DENIED && normal != ERROR_BUSY {
            return normal;
        }
        type PfnNtUnloadKey2 = unsafe extern "system" fn(*mut OBJECT_ATTRIBUTES, ULONG) -> i32;
        type PfnRtlNtStatusToDosError = unsafe extern "system" fn(i32) -> ULONG;
        let ntdll = sys::GetModuleHandleW(to_wide("ntdll.dll").as_ptr());
        if ntdll.is_null() {
            return normal;
        }
        let unload_ptr = sys::GetProcAddress(ntdll, c"NtUnloadKey2".as_ptr());
        let err_ptr = sys::GetProcAddress(ntdll, c"RtlNtStatusToDosError".as_ptr());
        if unload_ptr.is_null() || err_ptr.is_null() {
            return normal;
        }
        let unload: PfnNtUnloadKey2 = core::mem::transmute(unload_ptr);
        let to_dos: PfnRtlNtStatusToDosError = core::mem::transmute(err_ptr);

        let mut path_w: Vec<u16> = format!("\\Registry\\Machine\\{mount}").encode_utf16().collect();
        let byte_len = (path_w.len() * 2) as WORD;
        let mut ustr = UNICODE_STRING {
            Length: byte_len,
            MaximumLength: byte_len,
            Buffer: path_w.as_mut_ptr(),
        };
        let mut attrs = OBJECT_ATTRIBUTES {
            Length: core::mem::size_of::<OBJECT_ATTRIBUTES>() as ULONG,
            RootDirectory: ptr::null_mut(),
            ObjectName: &mut ustr,
            Attributes: 0x40, // OBJ_CASE_INSENSITIVE
            SecurityDescriptor: ptr::null_mut(),
            SecurityQualityOfService: ptr::null_mut(),
        };
        let status = unload(&mut attrs, 1);
        if status >= 0 {
            ERROR_SUCCESS
        } else {
            to_dos(status) as i32
        }
    }
}

/// Check that no parent directory or target file is a Windows reparse point.
pub fn parents_safe(path: &str) -> bool {
    unsafe {
        let bytes = path.as_bytes();
        for i in 3..bytes.len() {
            if bytes[i] != b'\\' {
                continue;
            }
            let a = sys::GetFileAttributesW(to_wide(&path[..i]).as_ptr());
            if a != INVALID_FILE_ATTRIBUTES
                && ((a & FILE_ATTRIBUTE_REPARSE_POINT) != 0 || (a & FILE_ATTRIBUTE_DIRECTORY) == 0)
            {
                return false;
            }
        }
        let a = sys::GetFileAttributesW(to_wide(path).as_ptr());
        a == INVALID_FILE_ATTRIBUTES || (a & FILE_ATTRIBUTE_REPARSE_POINT) == 0
    }
}

/// Copy `source` to `target` (clearing read-only if needed) and verify SHA-256 equals `expected`.
pub fn verified_copy(source: &str, target: &str, expected: &str) -> bool {
    if !parents_safe(target) {
        return false;
    }
    if digest_file_hex(Path::new(target)).as_deref() == Some(expected) {
        return true;
    }
    unsafe {
        let tw = to_wide(target);
        let attrs = sys::GetFileAttributesW(tw.as_ptr());
        if attrs != INVALID_FILE_ATTRIBUTES
            && (attrs & FILE_ATTRIBUTE_READONLY) != 0
            && sys::SetFileAttributesW(tw.as_ptr(), attrs & !FILE_ATTRIBUTE_READONLY) == 0
        {
            return false;
        }
        sys::CopyFileW(to_wide(source).as_ptr(), tw.as_ptr(), 0) != 0
            && digest_file_hex(Path::new(target)).as_deref() == Some(expected)
    }
}

fn device_reg_property_sz(set: HDEVINFO, dev: &mut SP_DEVINFO_DATA, prop: DWORD) -> String {
    unsafe {
        let mut buf = [0u16; 4096];
        let mut reg_type = 0u32;
        let mut bytes = 0u32;
        if sys::SetupDiGetDeviceRegistryPropertyW(
            set,
            dev,
            prop,
            &mut reg_type,
            buf.as_mut_ptr() as *mut BYTE,
            (buf.len() * 2) as DWORD,
            &mut bytes,
        ) == 0
            || reg_type != REG_SZ
            || bytes < 2
            || (bytes as usize) > buf.len() * 2
            || (bytes & 1) != 0
            || buf[(bytes as usize / 2) - 1] != 0
        {
            return String::new();
        }
        from_wide_nul(&buf[..(bytes as usize / 2)])
    }
}

fn change_device_state(set: HDEVINFO, dev: &mut SP_DEVINFO_DATA, change: DWORD) -> bool {
    let params = SP_PROPCHANGE_PARAMS {
        ClassInstallHeader: SP_CLASSINSTALL_HEADER {
            cbSize: core::mem::size_of::<SP_CLASSINSTALL_HEADER>() as DWORD,
            InstallFunction: DIF_PROPERTYCHANGE,
        },
        StateChange: change,
        Scope: DICS_FLAG_GLOBAL,
        HwProfile: 0,
    };
    unsafe {
        sys::SetupDiSetClassInstallParamsW(
            set,
            dev,
            &params.ClassInstallHeader,
            core::mem::size_of::<SP_PROPCHANGE_PARAMS>() as DWORD,
        ) != 0
            && sys::SetupDiCallClassInstaller(DIF_PROPERTYCHANGE, set, dev) != 0
    }
}

unsafe fn delete_registry_tree(parent: HKEY, name: &str, depth: u32, quota: &mut u32) -> bool {
    if depth > 16 || *quota == 0 {
        return false;
    }
    *quota -= 1;
    let wname = to_wide(name);
    let mut key: HKEY = ptr::null_mut();
    if sys::RegOpenKeyExW(parent, wname.as_ptr(), 0, KEY_ALL_ACCESS, &mut key) != ERROR_SUCCESS {
        return false;
    }
    for _ in 0..4096u32 {
        let mut child = [0u16; 256];
        let mut count = child.len() as DWORD;
        let st = sys::RegEnumKeyExW(
            key,
            0,
            child.as_mut_ptr(),
            &mut count,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
        if st == ERROR_NO_MORE_ITEMS {
            sys::RegCloseKey(key);
            return sys::RegDeleteKeyW(parent, wname.as_ptr()) == ERROR_SUCCESS;
        }
        if st != ERROR_SUCCESS
            || !delete_registry_tree(
                key,
                &from_wide_nul(&child[..count as usize]),
                depth + 1,
                quota,
            )
        {
            break;
        }
    }
    sys::RegCloseKey(key);
    false
}

unsafe fn copy_registry_tree(source: HKEY, target: HKEY, depth: u32, quota: &mut u32) -> bool {
    if depth > 16 || *quota == 0 {
        return false;
    }
    *quota -= 1;

    // Delete target values absent in source.
    let mut current = Vec::new();
    for i in 0..4096u32 {
        let mut name = [0u16; 512];
        let mut count = name.len() as DWORD;
        let st = sys::RegEnumValueW(
            target,
            i,
            name.as_mut_ptr(),
            &mut count,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
        if st == ERROR_NO_MORE_ITEMS {
            break;
        }
        if st != ERROR_SUCCESS || i == 4095 {
            return false;
        }
        current.push(from_wide_nul(&name[..count as usize]));
    }
    for name in &current {
        let wn = to_wide(name);
        if sys::RegQueryValueExW(
            source,
            wn.as_ptr(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        ) == ERROR_FILE_NOT_FOUND
            && sys::RegDeleteValueW(target, wn.as_ptr()) != ERROR_SUCCESS
        {
            return false;
        }
    }

    // Copy all source values into target.
    for i in 0..4096u32 {
        let mut name = [0u16; 512];
        let mut count = name.len() as DWORD;
        let mut bytes = 0u32;
        let mut val_type = 0u32;
        let st = sys::RegEnumValueW(
            source,
            i,
            name.as_mut_ptr(),
            &mut count,
            ptr::null_mut(),
            &mut val_type,
            ptr::null_mut(),
            &mut bytes,
        );
        if st == ERROR_NO_MORE_ITEMS {
            break;
        }
        if st != ERROR_SUCCESS || bytes > 1024 * 1024 || i == 4095 {
            return false;
        }
        let mut value = vec![0u8; (bytes as usize).max(1)];
        if sys::RegQueryValueExW(
            source,
            name.as_ptr(),
            ptr::null_mut(),
            &mut val_type,
            value.as_mut_ptr(),
            &mut bytes,
        ) != ERROR_SUCCESS
            || sys::RegSetValueExW(target, name.as_ptr(), 0, val_type, value.as_ptr(), bytes)
                != ERROR_SUCCESS
        {
            return false;
        }
    }

    // Prune extra subkeys (leaving top-level PnP-owned Enum intact).
    let mut children = Vec::new();
    for i in 0..4096u32 {
        let mut name = [0u16; 256];
        let mut count = name.len() as DWORD;
        let st = sys::RegEnumKeyExW(
            target,
            i,
            name.as_mut_ptr(),
            &mut count,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
        if st == ERROR_NO_MORE_ITEMS {
            break;
        }
        if st != ERROR_SUCCESS || i == 4095 {
            return false;
        }
        children.push(from_wide_nul(&name[..count as usize]));
    }
    for name in &children {
        if depth == 0 && name.eq_ignore_ascii_case("Enum") {
            continue;
        }
        let mut orig: HKEY = ptr::null_mut();
        let st = sys::RegOpenKeyExW(source, to_wide(name).as_ptr(), 0, KEY_READ, &mut orig);
        if !orig.is_null() {
            sys::RegCloseKey(orig);
        }
        if st == ERROR_FILE_NOT_FOUND {
            if !delete_registry_tree(target, name, depth + 1, quota) {
                return false;
            }
        } else if st != ERROR_SUCCESS {
            return false;
        }
    }

    // Recurse into source subkeys.
    for i in 0..4096u32 {
        let mut name = [0u16; 256];
        let mut count = name.len() as DWORD;
        let st = sys::RegEnumKeyExW(
            source,
            i,
            name.as_mut_ptr(),
            &mut count,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
        if st == ERROR_NO_MORE_ITEMS {
            return sys::RegFlushKey(target) == ERROR_SUCCESS;
        }
        if st != ERROR_SUCCESS || i == 4095 {
            return false;
        }
        let child = from_wide_nul(&name[..count as usize]);
        if depth == 0 && child.eq_ignore_ascii_case("Enum") {
            continue;
        }
        let (mut from, mut to) = (ptr::null_mut(), ptr::null_mut());
        let wc = to_wide(&child);
        let ok = sys::RegOpenKeyExW(source, wc.as_ptr(), 0, KEY_READ, &mut from) == ERROR_SUCCESS
            && sys::RegCreateKeyExW(
                target,
                wc.as_ptr(),
                0,
                ptr::null_mut(),
                0,
                KEY_ALL_ACCESS,
                ptr::null_mut(),
                &mut to,
                ptr::null_mut(),
            ) == ERROR_SUCCESS
            && copy_registry_tree(from, to, depth + 1, quota);
        if !from.is_null() {
            sys::RegCloseKey(from);
        }
        if !to.is_null() {
            sys::RegCloseKey(to);
        }
        if !ok {
            return false;
        }
    }
    false
}

fn write_device_binding(
    set: HDEVINFO,
    dev: &mut SP_DEVINFO_DATA,
    instance: &str,
    driver: &str,
    service: &str,
    class_guid: &str,
    name: &str,
    config: DWORD,
) -> bool {
    unsafe {
        let mut observed = [0u16; 4096];
        if sys::SetupDiGetDeviceInstanceIdW(
            set,
            dev,
            observed.as_mut_ptr(),
            observed.len() as DWORD,
            ptr::null_mut(),
        ) == 0
            || !from_wide_nul(&observed).eq_ignore_ascii_case(instance)
        {
            return false;
        }
        let path = format!("SYSTEM\\CurrentControlSet\\Enum\\{instance}");
        let mut key: HKEY = ptr::null_mut();
        if sys::RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            to_wide(&path).as_ptr(),
            0,
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            &mut key,
        ) != ERROR_SUCCESS
        {
            return false;
        }
        let mut ok = true;
        for (val_name, val_str) in [
            ("Driver", driver),
            ("Service", service),
            ("ClassGUID", class_guid),
            ("FriendlyName", name),
        ] {
            let wn = to_wide(val_name);
            let st = if val_str.is_empty() {
                sys::RegDeleteValueW(key, wn.as_ptr())
            } else {
                let wv = to_wide(val_str);
                let bytes: Vec<u8> = wv.iter().flat_map(|w| w.to_le_bytes()).collect();
                sys::RegSetValueExW(key, wn.as_ptr(), 0, REG_SZ, bytes.as_ptr(), bytes.len() as DWORD)
            };
            ok = ok && (st == ERROR_SUCCESS || (val_str.is_empty() && st == ERROR_FILE_NOT_FOUND));
        }
        let cfg_bytes = config.to_le_bytes();
        ok = ok
            && sys::RegSetValueExW(
                key,
                to_wide("ConfigFlags").as_ptr(),
                0,
                REG_DWORD,
                cfg_bytes.as_ptr(),
                4,
            ) == ERROR_SUCCESS
            && sys::RegFlushKey(key) == ERROR_SUCCESS;
        sys::RegCloseKey(key);
        ok
    }
}

/// Stateful transaction recovery handler confined to one verified package plan directory.
pub struct Recovery {
    cache: String,
    state_path: PathBuf,
    windows: String,
    store: IniStore,
}

impl Recovery {
    pub fn new(cache: String, windows: String) -> Self {
        let state_path = PathBuf::from(format!("{cache}\\recovery.ini"));
        let store = IniStore::load(&state_path);
        Self {
            cache,
            state_path,
            windows,
            store,
        }
    }

    fn save_state(&self) -> bool {
        self.store.save(&self.state_path).is_ok()
    }

    fn snapshot_service(&mut self, name: &str, count: &mut u32) -> bool {
        if !is_valid_component(name) || *count >= 256 {
            return false;
        }
        for i in 0..*count {
            if self
                .store
                .get(&format!("service{i}"), "name")
                .eq_ignore_ascii_case(name)
            {
                return true;
            }
        }
        let section = format!("service{}", *count);
        let path = format!("SYSTEM\\CurrentControlSet\\Services\\{name}");
        unsafe {
            let mut key: HKEY = ptr::null_mut();
            let opened = sys::RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                to_wide(&path).as_ptr(),
                0,
                KEY_READ,
                &mut key,
            );
            if opened != ERROR_SUCCESS && opened != ERROR_FILE_NOT_FOUND {
                return false;
            }
            self.store.set(&section, "name", name);
            self.store
                .set(&section, "existed", if opened == ERROR_SUCCESS { "1" } else { "0" });
            let mut ok = true;
            if opened == ERROR_SUCCESS {
                let backup = format!("{}\\service-{}.hiv", self.cache, *count);
                let mut start = 0u32;
                let mut val_type = 0u32;
                let mut bytes = 4u32;
                ok = sys::RegQueryValueExW(
                    key,
                    to_wide("Start").as_ptr(),
                    ptr::null_mut(),
                    &mut val_type,
                    &mut start as *mut u32 as *mut BYTE,
                    &mut bytes,
                ) == ERROR_SUCCESS
                    && val_type == REG_DWORD
                    && bytes == 4
                    && start <= SERVICE_DISABLED
                    && sys::RegSaveKeyW(key, to_wide(&backup).as_ptr(), ptr::null_mut())
                        == ERROR_SUCCESS;
                sys::RegCloseKey(key);
                if ok {
                    if let Some(h) = digest_file_hex(Path::new(&backup)) {
                        self.store.set(&section, "start", &start.to_string());
                        self.store.set(&section, "sha256", &h);
                    } else {
                        ok = false;
                    }
                }
            }
            if ok {
                *count += 1;
            }
            ok
        }
    }

    fn restore_service_hive(&self, target: HKEY, backup: &str, hash: &str) -> bool {
        if !sha256::is_valid_hex(hash)
            || digest_file_hex(Path::new(backup)).as_deref() != Some(hash)
        {
            return false;
        }
        let mount = format!("QLPackageRecovery-{hash}");
        let working = format!("{}\\mount-{hash}.hiv", self.cache);
        if !verified_copy(backup, &working, hash) {
            return false;
        }
        unsafe {
            let wm = to_wide(&mount);
            if sys::RegLoadKeyW(HKEY_LOCAL_MACHINE, wm.as_ptr(), to_wide(&working).as_ptr())
                != ERROR_SUCCESS
            {
                return false;
            }
            let mut orig: HKEY = ptr::null_mut();
            let mut quota = 4096u32;
            let ok = sys::RegOpenKeyExW(HKEY_LOCAL_MACHINE, wm.as_ptr(), 0, KEY_READ, &mut orig)
                == ERROR_SUCCESS
                && copy_registry_tree(orig, target, 0, &mut quota);
            if !orig.is_null() {
                sys::RegCloseKey(orig);
            }
            let unloaded = unload_private_hive(&mount);
            ok && unloaded == ERROR_SUCCESS
        }
    }

    /// Snapshot original files, service hives, INF boot-start invariants, and matching PnP bindings.
    pub fn prepare(&mut self, plan: &GuestPlan, root: &str) -> bool {
        if self.store.get("transaction", "prepared") == "1" {
            for (i, f) in plan.files.iter().enumerate() {
                if f.destination.is_empty() {
                    continue;
                }
                let sec = format!("file{i}");
                let existed = self.store.get(&sec, "existed");
                let hash = self.store.get(&sec, "sha256");
                if (existed != "0" && existed != "1")
                    || (existed == "1"
                        && (!sha256::is_valid_hex(&hash)
                            || digest_file_hex(Path::new(&format!("{}\\backup-{i}", self.cache)))
                                .as_deref()
                                != Some(hash.as_str())))
                {
                    return false;
                }
            }
            return true;
        }

        if self.state_path.exists() || !enable_privilege("SeBackupPrivilege") {
            return false;
        }

        let mut services = 0u32;
        for (i, f) in plan.files.iter().enumerate() {
            if f.destination.is_empty() {
                continue;
            }
            let target = format!("{}\\{}", self.windows, f.destination);
            let sec = format!("file{i}");
            let attrs = unsafe { sys::GetFileAttributesW(to_wide(&target).as_ptr()) };
            let existed = attrs != INVALID_FILE_ATTRIBUTES;
            if !existed {
                let err = unsafe { sys::GetLastError() } as i32;
                if err != ERROR_FILE_NOT_FOUND && err != ERROR_PATH_NOT_FOUND {
                    return false;
                }
            }
            let hash = if existed {
                digest_file_hex(Path::new(&target)).unwrap_or_default()
            } else {
                String::new()
            };
            let backup = format!("{}\\backup-{i}", self.cache);
            if existed && (!sha256::is_valid_hex(&hash) || !verified_copy(&target, &backup, &hash))
            {
                return false;
            }
            self.store.set(&sec, "existed", if existed { "1" } else { "0" });
            self.store.set(&sec, "sha256", &hash);
            if !f.boot_service.is_empty() && !self.snapshot_service(&f.boot_service, &mut services)
            {
                return false;
            }
        }

        // Snapshot all INF AddService entries and reject demand-start downgrade of boot-start services.
        let mut all_ids = Vec::new();
        for driver in &plan.drivers {
            all_ids.extend(driver.ids.iter().cloned());
            let inf_path = format!("{root}\\{}", driver.inf);
            unsafe {
                let inf = sys::SetupOpenInfFileW(
                    to_wide(&inf_path).as_ptr(),
                    ptr::null(),
                    INF_STYLE_WIN4,
                    ptr::null_mut(),
                );
                if inf == INVALID_HANDLE_VALUE {
                    return false;
                }
                let mut ok = true;
                for i in 0..1024u32 {
                    let mut section = [0u16; 256];
                    let mut req = 0u32;
                    if sys::SetupEnumInfSectionsW(
                        inf,
                        i,
                        section.as_mut_ptr(),
                        section.len() as UINT,
                        &mut req,
                    ) == 0
                    {
                        ok = sys::GetLastError() as i32 == ERROR_NO_MORE_ITEMS;
                        break;
                    }
                    let mut ctx = INFCONTEXT::default();
                    let w_add = to_wide("AddService");
                    if sys::SetupFindFirstLineW(inf, section.as_ptr(), w_add.as_ptr(), &mut ctx)
                        != 0
                    {
                        loop {
                            let mut svc_name = [0u16; 180];
                            let mut svc_sec = [0u16; 256];
                            let mut start_line = INFCONTEXT::default();
                            let mut desired_start = 0i32;
                            if sys::SetupGetStringFieldW(
                                &ctx,
                                1,
                                svc_name.as_mut_ptr(),
                                svc_name.len() as DWORD,
                                ptr::null_mut(),
                            ) == 0
                                || sys::SetupGetStringFieldW(
                                    &ctx,
                                    3,
                                    svc_sec.as_mut_ptr(),
                                    svc_sec.len() as DWORD,
                                    ptr::null_mut(),
                                ) == 0
                                || sys::SetupFindFirstLineW(
                                    inf,
                                    svc_sec.as_ptr(),
                                    to_wide("StartType").as_ptr(),
                                    &mut start_line,
                                ) == 0
                                || sys::SetupGetIntField(&start_line, 1, &mut desired_start) == 0
                            {
                                ok = false;
                                break;
                            }
                            let svc = from_wide_nul(&svc_name);
                            if !self.snapshot_service(&svc, &mut services) {
                                ok = false;
                                break;
                            }
                            let svc_path = format!("SYSTEM\\CurrentControlSet\\Services\\{svc}");
                            let mut existing: HKEY = ptr::null_mut();
                            if sys::RegOpenKeyExW(
                                HKEY_LOCAL_MACHINE,
                                to_wide(&svc_path).as_ptr(),
                                0,
                                KEY_QUERY_VALUE,
                                &mut existing,
                            ) == ERROR_SUCCESS
                            {
                                let (mut start, mut vt, mut sz) = (0u32, 0u32, 4u32);
                                let q = sys::RegQueryValueExW(
                                    existing,
                                    to_wide("Start").as_ptr(),
                                    ptr::null_mut(),
                                    &mut vt,
                                    &mut start as *mut u32 as *mut BYTE,
                                    &mut sz,
                                );
                                sys::RegCloseKey(existing);
                                if q != ERROR_SUCCESS
                                    || vt != REG_DWORD
                                    || sz != 4
                                    || (start == SERVICE_BOOT_START
                                        && desired_start as DWORD != SERVICE_BOOT_START)
                                {
                                    ok = false;
                                    break;
                                }
                            }
                            if sys::SetupFindNextMatchLineW(&ctx, w_add.as_ptr(), &mut ctx) == 0 {
                                break;
                            }
                        }
                    }
                    if !ok || i == 1023 {
                        ok = false;
                        break;
                    }
                }
                sys::SetupCloseInfFile(inf);
                if !ok {
                    return false;
                }
            }
        }

        // Snapshot matching present PnP device bindings.
        let mut devices = 0u32;
        unsafe {
            let set = sys::SetupDiGetClassDevsW(
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
                DIGCF_ALLCLASSES | DIGCF_PRESENT,
            );
            if set == INVALID_HANDLE_VALUE {
                return false;
            }
            let mut ok = true;
            for i in 0..4096u32 {
                let mut dev = SP_DEVINFO_DATA {
                    cbSize: core::mem::size_of::<SP_DEVINFO_DATA>() as DWORD,
                    ..Default::default()
                };
                if sys::SetupDiEnumDeviceInfo(set, i, &mut dev) == 0 {
                    ok = sys::GetLastError() as i32 == ERROR_NO_MORE_ITEMS;
                    break;
                }
                let mut hw = [0u16; 4096];
                let (mut vt, mut needed) = (0u32, 0u32);
                if sys::SetupDiGetDeviceRegistryPropertyW(
                    set,
                    &mut dev,
                    SPDRP_HARDWAREID,
                    &mut vt,
                    hw.as_mut_ptr() as *mut BYTE,
                    (hw.len() * 2) as DWORD,
                    &mut needed,
                ) == 0
                {
                    if sys::GetLastError() as i32 == ERROR_INSUFFICIENT_BUFFER {
                        ok = false;
                        break;
                    }
                    continue;
                }
                let words = needed as usize / 2;
                if vt != 7 || needed as usize > hw.len() * 2 || words < 2 || (needed & 1) != 0 {
                    ok = false;
                    break;
                }
                let matched = hw[..words]
                    .split(|&w| w == 0)
                    .filter(|s| !s.is_empty())
                    .map(String::from_utf16_lossy)
                    .any(|id| all_ids.iter().any(|want| want.eq_ignore_ascii_case(&id)));
                if !matched {
                    continue;
                }

                let sec = format!("device{devices}");
                let drv_key = sys::SetupDiOpenDevRegKey(
                    set,
                    &mut dev,
                    DICS_FLAG_GLOBAL,
                    0,
                    DIREG_DRV,
                    KEY_QUERY_VALUE,
                );
                let mut prev_inf = String::new();
                let mut class_hash = String::new();
                if drv_key != INVALID_HANDLE_VALUE {
                    let mut buf = [0u16; 260];
                    let (mut bytes, mut itype) = ((buf.len() * 2) as DWORD, 0u32);
                    let st = sys::RegQueryValueExW(
                        drv_key,
                        to_wide("InfPath").as_ptr(),
                        ptr::null_mut(),
                        &mut itype,
                        buf.as_mut_ptr() as *mut BYTE,
                        &mut bytes,
                    );
                    let class_bak = format!("{}\\device-{devices}.class.hiv", self.cache);
                    let saved = sys::RegSaveKeyW(drv_key, to_wide(&class_bak).as_ptr(), ptr::null_mut())
                        == ERROR_SUCCESS;
                    sys::RegCloseKey(drv_key);
                    if st == ERROR_SUCCESS && itype == REG_SZ && bytes >= 2 && (bytes & 1) == 0 && saved {
                        prev_inf = from_wide_nul(&buf[..(bytes as usize / 2)]);
                        class_hash = digest_file_hex(Path::new(&class_bak)).unwrap_or_default();
                    }
                    if !is_valid_component(&prev_inf) || !sha256::is_valid_hex(&class_hash) {
                        ok = false;
                        break;
                    }
                }
                let prev_path = if prev_inf.is_empty() {
                    String::new()
                } else {
                    format!("{}\\inf\\{prev_inf}", self.windows)
                };
                let old_inf_hash = if prev_path.is_empty() {
                    String::new()
                } else {
                    digest_file_hex(Path::new(&prev_path)).unwrap_or_default()
                };
                let service = device_reg_property_sz(set, &mut dev, SPDRP_SERVICE);
                let (mut cfg, mut cfg_t, mut cfg_b) = (0u32, 0u32, 0u32);
                let cfg_ok = sys::SetupDiGetDeviceRegistryPropertyW(
                    set,
                    &mut dev,
                    SPDRP_CONFIGFLAGS,
                    &mut cfg_t,
                    &mut cfg as *mut u32 as *mut BYTE,
                    4,
                    &mut cfg_b,
                ) != 0;
                if (cfg_ok && (cfg_t != REG_DWORD || cfg_b != 4))
                    || (!cfg_ok && sys::GetLastError() as i32 != ERROR_INVALID_DATA)
                {
                    ok = false;
                    break;
                }
                let mut inst_buf = [0u16; 4096];
                if sys::SetupDiGetDeviceInstanceIdW(
                    set,
                    &mut dev,
                    inst_buf.as_mut_ptr(),
                    inst_buf.len() as DWORD,
                    ptr::null_mut(),
                ) == 0
                {
                    ok = false;
                    break;
                }
                self.store.set(&sec, "instance", &from_wide_nul(&inst_buf));
                self.store.set(&sec, "service", &service);
                self.store
                    .set(&sec, "driver", &device_reg_property_sz(set, &mut dev, SPDRP_DRIVER));
                self.store.set(&sec, "class_sha256", &class_hash);
                self.store.set(
                    &sec,
                    "class_guid",
                    &device_reg_property_sz(set, &mut dev, SPDRP_CLASSGUID),
                );
                self.store.set(&sec, "config", &cfg.to_string());
                self.store.set(
                    &sec,
                    "name",
                    &device_reg_property_sz(set, &mut dev, SPDRP_FRIENDLYNAME),
                );
                self.store.set(&sec, "inf_sha256", &old_inf_hash);
                if !prev_path.is_empty()
                    && (!sha256::is_valid_hex(&old_inf_hash)
                        || !verified_copy(
                            &prev_path,
                            &format!("{}\\device-{devices}.inf", self.cache),
                            &old_inf_hash,
                        ))
                {
                    ok = false;
                    break;
                }
                if !service.is_empty() && !self.snapshot_service(&service, &mut services) {
                    ok = false;
                    break;
                }
                devices += 1;
                if devices >= 256 || i == 4095 {
                    ok = false;
                    break;
                }
            }
            sys::SetupDiDestroyDeviceInfoList(set);
            if !ok {
                return false;
            }
        }

        self.store.set("transaction", "services", &services.to_string());
        self.store.set("transaction", "devices", &devices.to_string());
        self.store.set("transaction", "prepared", "1");
        self.save_state()
    }

    /// Restore original device bindings, service hives, and queue original files for next boot.
    pub fn restore(&mut self, plan: &GuestPlan, remove_only: bool) -> bool {
        if self.store.get("transaction", "prepared") != "1"
            || !enable_privilege("SeRestorePrivilege")
        {
            return false;
        }
        let devices = parse_ini_number(&self.store.get("transaction", "devices"));
        let services = parse_ini_number(&self.store.get("transaction", "services"));
        if devices > 256 || services > 256 {
            return false;
        }

        unsafe {
            let set = sys::SetupDiCreateDeviceInfoList(ptr::null(), ptr::null_mut());
            if set == INVALID_HANDLE_VALUE {
                return false;
            }
            let mut ok = true;
            for i in 0..devices {
                let sec = format!("device{i}");
                let instance = self.store.get(&sec, "instance");
                let mut dev = SP_DEVINFO_DATA {
                    cbSize: core::mem::size_of::<SP_DEVINFO_DATA>() as DWORD,
                    ..Default::default()
                };
                if instance.is_empty()
                    || sys::SetupDiOpenDeviceInfoW(set, to_wide(&instance).as_ptr(), ptr::null_mut(), 0, &mut dev)
                        == 0
                    || !change_device_state(set, &mut dev, DICS_DISABLE)
                {
                    ok = false;
                    break;
                }
                if remove_only {
                    ok = write_device_binding(
                        set,
                        &mut dev,
                        &instance,
                        "",
                        "",
                        "",
                        "",
                        CONFIGFLAG_DISABLED,
                    );
                    if !ok {
                        break;
                    }
                    continue;
                }
                let inf_hash = self.store.get(&sec, "inf_sha256");
                if !inf_hash.is_empty() {
                    let inf_bak = format!("{}\\device-{i}.inf", self.cache);
                    if !sha256::is_valid_hex(&inf_hash)
                        || digest_file_hex(Path::new(&inf_bak)).as_deref() != Some(inf_hash.as_str())
                    {
                        ok = false;
                        break;
                    }
                }
                let driver = self.store.get(&sec, "driver");
                let class_hash = self.store.get(&sec, "class_sha256");
                if !driver.is_empty() {
                    let valid_drv = driver.len() < 100
                        && !driver.contains("..")
                        && driver
                            .bytes()
                            .all(|b| b.is_ascii_hexdigit() || b"{}-\\".contains(&b));
                    let path = format!("SYSTEM\\CurrentControlSet\\Control\\Class\\{driver}");
                    let mut key: HKEY = ptr::null_mut();
                    ok = valid_drv
                        && sys::RegOpenKeyExW(
                            HKEY_LOCAL_MACHINE,
                            to_wide(&path).as_ptr(),
                            0,
                            KEY_ALL_ACCESS,
                            &mut key,
                        ) == ERROR_SUCCESS
                        && self.restore_service_hive(
                            key,
                            &format!("{}\\device-{i}.class.hiv", self.cache),
                            &class_hash,
                        );
                    if !key.is_null() {
                        sys::RegCloseKey(key);
                    }
                }
                let config = parse_ini_number(&self.store.get(&sec, "config"));
                ok = ok
                    && config < MAX_INI_NUMBER
                    && write_device_binding(
                        set,
                        &mut dev,
                        &instance,
                        &driver,
                        &self.store.get(&sec, "service"),
                        &self.store.get(&sec, "class_guid"),
                        &self.store.get(&sec, "name"),
                        config | CONFIGFLAG_DISABLED,
                    );
                if !ok {
                    break;
                }
            }
            sys::SetupDiDestroyDeviceInfoList(set);
            if !ok || remove_only {
                if ok {
                    self.store
                        .set("transaction", "result", "bindings_removed_files_preserved");
                    return self.save_state();
                }
                return false;
            }

            for i in 0..services {
                let sec = format!("service{i}");
                let name = self.store.get(&sec, "name");
                if !is_valid_component(&name) {
                    return false;
                }
                let path = format!("SYSTEM\\CurrentControlSet\\Services\\{name}");
                let mut key: HKEY = ptr::null_mut();
                if sys::RegCreateKeyExW(
                    HKEY_LOCAL_MACHINE,
                    to_wide(&path).as_ptr(),
                    0,
                    ptr::null_mut(),
                    0,
                    KEY_ALL_ACCESS,
                    ptr::null_mut(),
                    &mut key,
                    ptr::null_mut(),
                ) != ERROR_SUCCESS
                {
                    return false;
                }
                let ok = if self.store.get(&sec, "existed") == "1" {
                    self.restore_service_hive(
                        key,
                        &format!("{}\\service-{i}.hiv", self.cache),
                        &self.store.get(&sec, "sha256"),
                    )
                } else {
                    let dis = SERVICE_DISABLED.to_le_bytes();
                    sys::RegSetValueExW(
                        key,
                        to_wide("Start").as_ptr(),
                        0,
                        REG_DWORD,
                        dis.as_ptr(),
                        4,
                    ) == ERROR_SUCCESS
                } && sys::RegFlushKey(key) == ERROR_SUCCESS;
                sys::RegCloseKey(key);
                if !ok {
                    return false;
                }
            }

            for (i, f) in plan.files.iter().enumerate() {
                if f.destination.is_empty() {
                    continue;
                }
                let target = format!("{}\\{}", self.windows, f.destination);
                let sec = format!("file{i}");
                let orig_hash = self.store.get(&sec, "sha256");
                let current = digest_file_hex(Path::new(&target)).unwrap_or_default();
                if !parents_safe(&target)
                    || (!current.is_empty() && current != f.hash && current != orig_hash)
                {
                    return false;
                }
                if self.store.get(&sec, "existed") == "1" && (current != orig_hash || f.reboot) {
                    let backup = format!("{}\\backup-{i}", self.cache);
                    let pending = format!("{}\\restore-{i}", self.cache);
                    if !sha256::is_valid_hex(&orig_hash)
                        || !verified_copy(&backup, &pending, &orig_hash)
                        || sys::MoveFileExW(
                            to_wide(&pending).as_ptr(),
                            to_wide(&target).as_ptr(),
                            MOVEFILE_REPLACE_EXISTING | MOVEFILE_DELAY_UNTIL_REBOOT,
                        ) == 0
                    {
                        return false;
                    }
                } else if self.store.get(&sec, "existed") == "0"
                    && sys::MoveFileExW(
                        to_wide(&target).as_ptr(),
                        ptr::null(),
                        MOVEFILE_DELAY_UNTIL_REBOOT,
                    ) == 0
                {
                    return false;
                }
            }
        }
        self.store
            .set("transaction", "result", "rollback_queued_restart_required");
        self.save_state()
    }

    pub fn original_start(&self, service: &str) -> u32 {
        let count = parse_ini_number(&self.store.get("transaction", "services"));
        if count > 256 {
            return MAX_INI_NUMBER;
        }
        for i in 0..count {
            let sec = format!("service{i}");
            if self.store.get(&sec, "name").eq_ignore_ascii_case(service) {
                return if self.store.get(&sec, "existed") == "1" {
                    parse_ini_number(&self.store.get(&sec, "start"))
                } else {
                    MAX_INI_NUMBER
                };
            }
        }
        MAX_INI_NUMBER
    }

    pub fn finish_bindings(&self) -> bool {
        let count = parse_ini_number(&self.store.get("transaction", "devices"));
        if count > 256 {
            return false;
        }
        unsafe {
            let set = sys::SetupDiCreateDeviceInfoList(ptr::null(), ptr::null_mut());
            if set == INVALID_HANDLE_VALUE {
                return false;
            }
            let mut ok = true;
            for i in 0..count {
                let sec = format!("device{i}");
                let instance = self.store.get(&sec, "instance");
                let config = parse_ini_number(&self.store.get(&sec, "config"));
                let mut dev = SP_DEVINFO_DATA {
                    cbSize: core::mem::size_of::<SP_DEVINFO_DATA>() as DWORD,
                    ..Default::default()
                };
                ok = config < MAX_INI_NUMBER
                    && !instance.is_empty()
                    && sys::SetupDiOpenDeviceInfoW(
                        set,
                        to_wide(&instance).as_ptr(),
                        ptr::null_mut(),
                        0,
                        &mut dev,
                    ) != 0
                    && write_device_binding(
                        set,
                        &mut dev,
                        &instance,
                        &self.store.get(&sec, "driver"),
                        &self.store.get(&sec, "service"),
                        &self.store.get(&sec, "class_guid"),
                        &self.store.get(&sec, "name"),
                        config,
                    );
                if ok && (config & CONFIGFLAG_DISABLED) == 0 {
                    ok = change_device_state(set, &mut dev, DICS_ENABLE);
                }
                if !ok {
                    break;
                }
            }
            sys::SetupDiDestroyDeviceInfoList(set);
            ok
        }
    }

    pub fn original_files(&self, plan: &GuestPlan) -> bool {
        if self.store.get("transaction", "prepared") != "1" {
            return false;
        }
        for (i, f) in plan.files.iter().enumerate() {
            if f.destination.is_empty() {
                continue;
            }
            let sec = format!("file{i}");
            let orig = self.store.get(&sec, "sha256");
            let target = format!("{}\\{}", self.windows, f.destination);
            let existed = self.store.get(&sec, "existed");
            if existed == "1"
                && (!sha256::is_valid_hex(&orig)
                    || digest_file_hex(Path::new(&target)).as_deref() != Some(orig.as_str()))
            {
                return false;
            }
            if existed == "0" {
                let attrs = unsafe { sys::GetFileAttributesW(to_wide(&target).as_ptr()) };
                let err = unsafe { sys::GetLastError() } as i32;
                if attrs != INVALID_FILE_ATTRIBUTES
                    || (err != ERROR_FILE_NOT_FOUND && err != ERROR_PATH_NOT_FOUND)
                {
                    return false;
                }
            }
        }
        true
    }
}
