// Module: qemu_lightning.opengl.icd_registration
// Purpose: Transactional, ACL-verified AMD64 and WOW64 OpenGL ICD registration under the Lightning display adapter.
// Created: 2026-12-25
// Architecture: Replaces icd_registration.{hpp,cpp} with pure Rust reusing icd_validation and deployment.

use crate::deployment::{
    final_path, fingerprint, is_under_prefix_ci, read_bounded_non_reparse_file, DIGEST_BYTES,
};
use crate::icd_validation::{
    decode_backup, decode_string, encode_backup, lightning_hardware_ids, validate_icd, Architecture,
    Backup, RegistryValue, MAXIMUM_BACKUP_BYTES, MAXIMUM_MODULE_BYTES, MAXIMUM_VALUE_BYTES,
};
use crate::runtime::ScopedHandle;
use crate::win_ffi::{sys, *};
use std::ffi::c_void;
use std::ptr::{null, null_mut};

const BACKUP_SUBKEY: &str = "SOFTWARE\\QemuLightning\\OpenGL";
const REGISTRATION_MUTEX: &str = "Global\\QemuLightningOpenGLIcdRegistration";
const LIGHTNING_ICD_BASENAME: &str = "QemuLightningOpenGL.dll";
const ICD_VERSION: DWORD = 0x0001_0000;
const ICD_FLAGS: DWORD = 1;

struct RegistrationSpec {
    backup_name: &'static str,
    values: [&'static str; 3],
}

const NATIVE_SPEC: RegistrationSpec = RegistrationSpec {
    backup_name: "QemuLightningOpenGLRegistration",
    values: ["OpenGLDriverName", "OpenGLVersion", "OpenGLFlags"],
};

const WOW_SPEC: RegistrationSpec = RegistrationSpec {
    backup_name: "QemuLightningOpenGLRegistrationWow",
    values: ["OpenGLDriverNameWow", "OpenGLVersionWow", "OpenGLFlagsWow"],
};

fn registration_spec(architecture: Architecture) -> &'static RegistrationSpec {
    match architecture {
        Architecture::X86 => &WOW_SPEC,
        Architecture::Amd64 => &NATIVE_SPEC,
    }
}

struct ScopedKey(HKEY);

impl Drop for ScopedKey {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            // SAFETY: Key is owned.
            unsafe {
                sys::RegCloseKey(self.0);
            }
        }
    }
}

struct ScopedMutex {
    handle: ScopedHandle,
    locked: bool,
}

impl ScopedMutex {
    fn acquire() -> Result<Self, DWORD> {
        let name_w = to_wide(REGISTRATION_MUTEX);
        // SAFETY: name_w is NUL-terminated UTF-16.
        let handle = ScopedHandle(unsafe { sys::CreateMutexW(null(), FALSE, name_w.as_ptr()) });
        if !handle.is_valid() {
            return Err(unsafe { sys::GetLastError() });
        }
        let waited = unsafe { sys::WaitForSingleObject(handle.0, 15_000) };
        if waited != WAIT_OBJECT_0 && waited != WAIT_ABANDONED {
            return Err(if waited == WAIT_TIMEOUT {
                ERROR_TIMEOUT
            } else {
                unsafe { sys::GetLastError() }
            });
        }
        Ok(Self {
            handle,
            locked: true,
        })
    }
}

impl Drop for ScopedMutex {
    fn drop(&mut self) {
        if self.locked {
            // SAFETY: Mutex is held by current thread.
            unsafe {
                sys::ReleaseMutex(self.handle.0);
            }
        }
    }
}

struct TrustedSids {
    system: [u8; SECURITY_MAX_SID_SIZE as usize],
    admins: [u8; SECURITY_MAX_SID_SIZE as usize],
    trusted_installer: PSID,
}

impl TrustedSids {
    fn create() -> Option<Self> {
        let mut sids = Self {
            system: [0u8; SECURITY_MAX_SID_SIZE as usize],
            admins: [0u8; SECURITY_MAX_SID_SIZE as usize],
            trusted_installer: null_mut(),
        };
        let mut sys_size = SECURITY_MAX_SID_SIZE;
        let mut adm_size = SECURITY_MAX_SID_SIZE;
        let nt_auth = SID_IDENTIFIER_AUTHORITY {
            Value: [0, 0, 0, 0, 0, 5],
        };
        // SAFETY: Buffers are SECURITY_MAX_SID_SIZE bytes; FreeSid called in Drop.
        unsafe {
            if sys::CreateWellKnownSid(
                WIN_LOCAL_SYSTEM_SID,
                null_mut(),
                sids.system.as_mut_ptr().cast::<c_void>(),
                &mut sys_size,
            ) == FALSE
                || sys::CreateWellKnownSid(
                    WIN_BUILTIN_ADMINISTRATORS_SID,
                    null_mut(),
                    sids.admins.as_mut_ptr().cast::<c_void>(),
                    &mut adm_size,
                ) == FALSE
                || sys::AllocateAndInitializeSid(
                    &nt_auth,
                    6,
                    80,
                    956_008_885,
                    3_418_522_649,
                    1_831_038_044,
                    1_853_292_631,
                    2_271_478_464,
                    0,
                    0,
                    &mut sids.trusted_installer,
                ) == FALSE
            {
                return None;
            }
        }
        Some(sids)
    }

    fn is_trusted(&self, sid: PSID) -> bool {
        if sid.is_null() {
            return false;
        }
        // SAFETY: All SID pointers are valid.
        unsafe {
            sys::EqualSid(sid, self.system.as_ptr() as PSID) != FALSE
                || sys::EqualSid(sid, self.admins.as_ptr() as PSID) != FALSE
                || sys::EqualSid(sid, self.trusted_installer) != FALSE
        }
    }
}

impl Drop for TrustedSids {
    fn drop(&mut self) {
        if !self.trusted_installer.is_null() {
            // SAFETY: Allocated by AllocateAndInitializeSid.
            unsafe {
                sys::FreeSid(self.trusted_installer);
            }
        }
    }
}

fn verify_object_acl(handle: HANDLE, sids: &TrustedSids) -> bool {
    let mut owner: PSID = null_mut();
    let mut dacl: PACL = null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: GetSecurityInfo populates owner, dacl, and LocalAlloc'd sd.
    let status = unsafe {
        sys::GetSecurityInfo(
            handle,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut sd,
        )
    };
    if status != ERROR_SUCCESS {
        return false;
    }
    let result = (|| {
        if dacl.is_null() || !sids.is_trusted(owner) {
            return false;
        }
        let mut info = ACL_SIZE_INFORMATION::default();
        if unsafe {
            sys::GetAclInformation(
                dacl,
                (&mut info as *mut ACL_SIZE_INFORMATION).cast::<c_void>(),
                std::mem::size_of::<ACL_SIZE_INFORMATION>() as DWORD,
                ACL_SIZE_INFO_CLASS,
            )
        } == FALSE
        {
            return false;
        }
        const WRITE_MASK: DWORD = FILE_WRITE_DATA
            | FILE_APPEND_DATA
            | FILE_WRITE_EA
            | FILE_DELETE_CHILD
            | FILE_WRITE_ATTRIBUTES
            | DELETE_RIGHT
            | WRITE_DAC
            | WRITE_OWNER
            | GENERIC_WRITE
            | GENERIC_ALL;
        for index in 0..info.AceCount {
            let mut ace_ptr: *mut c_void = null_mut();
            if unsafe { sys::GetAce(dacl, index, &mut ace_ptr) } == FALSE || ace_ptr.is_null() {
                return false;
            }
            // SAFETY: Ace pointer returned by GetAce.
            let header = unsafe { *(ace_ptr as *const ACE_HEADER) };
            if header.AceType == ACCESS_ALLOWED_ACE_TYPE {
                let ace = unsafe { &*(ace_ptr as *const ACCESS_ALLOWED_ACE) };
                if (ace.Mask & WRITE_MASK) != 0 {
                    let ace_sid = (&ace.SidStart as *const DWORD) as PSID;
                    if !sids.is_trusted(ace_sid) {
                        return false;
                    }
                }
            }
        }
        true
    })();
    if !sd.is_null() {
        // SAFETY: sd was allocated by GetSecurityInfo.
        unsafe {
            sys::LocalFree(sd);
        }
    }
    result
}

fn known_program_files_roots() -> Vec<String> {
    let mut roots = Vec::new();
    for csidl in [CSIDL_PROGRAM_FILES, CSIDL_PROGRAM_FILESX86] {
        let mut buf = [0u16; MAX_PATH];
        // SAFETY: SHGetFolderPathW writes at most MAX_PATH UTF-16 code units.
        if unsafe { sys::SHGetFolderPathW(null_mut(), csidl, null_mut(), SHGFP_TYPE_CURRENT, buf.as_mut_ptr()) } == 0 {
            let root = from_wide_slice(&buf);
            if !root.is_empty() {
                roots.push(root);
            }
        }
    }
    roots
}

fn validate_protected_icd_path(
    supplied: &str,
    architecture: Architecture,
) -> Result<(String, [u8; DIGEST_BYTES]), DWORD> {
    let supplied_w = to_wide(supplied);
    let handle = ScopedHandle(unsafe {
        sys::CreateFileW(
            supplied_w.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        )
    });
    if !handle.is_valid() {
        return Err(unsafe { sys::GetLastError() });
    }
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { sys::GetFileInformationByHandle(handle.0, &mut info) } == FALSE
        || (info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0
    {
        return Err(ERROR_BAD_PATHNAME);
    }
    let canonical = final_path(handle.0).ok_or(ERROR_BAD_PATHNAME)?;
    let Some(slash) = canonical.rfind('\\') else {
        return Err(ERROR_BAD_PATHNAME);
    };
    if !canonical[slash + 1..].eq_ignore_ascii_case(LIGHTNING_ICD_BASENAME) {
        return Err(ERROR_BAD_PATHNAME);
    }
    let roots = known_program_files_roots();
    if !roots.iter().any(|root| is_under_prefix_ci(&canonical, root)) {
        return Err(ERROR_ACCESS_DENIED);
    }
    let sids = TrustedSids::create().ok_or(ERROR_ACCESS_DENIED)?;
    if !verify_object_acl(handle.0, &sids) {
        return Err(ERROR_ACCESS_DENIED);
    }

    // Walk every ancestor directory up to the volume root verifying no reparse points & strict ACLs.
    let mut dir = canonical[..slash].to_string();
    loop {
        let dir_w = to_wide(&dir);
        let dir_h = ScopedHandle(unsafe {
            sys::CreateFileW(
                dir_w.as_ptr(),
                FILE_READ_ATTRIBUTES | 0x0002_0000, // READ_CONTROL
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                null_mut(),
            )
        });
        if !dir_h.is_valid() {
            return Err(ERROR_ACCESS_DENIED);
        }
        let mut dir_info = BY_HANDLE_FILE_INFORMATION::default();
        if unsafe { sys::GetFileInformationByHandle(dir_h.0, &mut dir_info) } == FALSE
            || (dir_info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) == 0
            || (dir_info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0
            || !verify_object_acl(dir_h.0, &sids)
        {
            return Err(ERROR_ACCESS_DENIED);
        }
        if roots.iter().any(|r| dir.eq_ignore_ascii_case(r)) {
            break;
        }
        let Some(parent_slash) = dir.rfind('\\') else {
            return Err(ERROR_ACCESS_DENIED);
        };
        if parent_slash <= 2 {
            return Err(ERROR_ACCESS_DENIED);
        }
        dir.truncate(parent_slash);
    }

    let canonical_w = to_wide(&canonical);
    let pe_bytes = read_bounded_non_reparse_file(&canonical_w, MAXIMUM_MODULE_BYTES)
        .ok_or(ERROR_INVALID_DATA)?;
    if !validate_icd(&pe_bytes, architecture) {
        return Err(ERROR_INVALID_DLL);
    }
    let digest = fingerprint(&canonical_w).ok_or(ERROR_INVALID_DATA)?;
    Ok((canonical, digest))
}

fn open_unique_lightning_driver_key(access: REGSAM) -> Result<ScopedKey, DWORD> {
    // SAFETY: Enumerates present display class devices via SetupAPI.
    let devs = unsafe { sys::SetupDiGetClassDevsW(&GUID_DEVCLASS_DISPLAY, null(), null_mut(), DIGCF_PRESENT) };
    if devs == INVALID_HANDLE_VALUE {
        return Err(unsafe { sys::GetLastError() });
    }
    let mut matched_dev: Option<SP_DEVINFO_DATA> = None;
    let mut index = 0u32;
    loop {
        let mut data = SP_DEVINFO_DATA::default();
        if unsafe { sys::SetupDiEnumDeviceInfo(devs, index, &mut data) } == FALSE {
            let err = unsafe { sys::GetLastError() };
            if err != ERROR_NO_MORE_ITEMS {
                unsafe { sys::SetupDiDestroyDeviceInfoList(devs) };
                return Err(err);
            }
            break;
        }
        let mut reg_type = 0u32;
        let mut needed = 0u32;
        unsafe {
            sys::SetupDiGetDeviceRegistryPropertyW(
                devs,
                &mut data,
                SPDRP_HARDWAREID,
                &mut reg_type,
                null_mut(),
                0,
                &mut needed,
            );
        }
        if needed > 0 && (needed as usize) <= MAXIMUM_VALUE_BYTES {
            let mut buf = vec![0u8; needed as usize];
            if unsafe {
                sys::SetupDiGetDeviceRegistryPropertyW(
                    devs,
                    &mut data,
                    SPDRP_HARDWAREID,
                    &mut reg_type,
                    buf.as_mut_ptr(),
                    needed,
                    &mut needed,
                )
            } != FALSE
                && reg_type == REG_MULTI_SZ
                && lightning_hardware_ids(&buf[..(needed as usize).min(buf.len())])
            {
                if matched_dev.is_some() {
                    unsafe { sys::SetupDiDestroyDeviceInfoList(devs) };
                    return Err(ERROR_ALREADY_EXISTS);
                }
                matched_dev = Some(data);
            }
        }
        index += 1;
    }

    let Some(mut target) = matched_dev else {
        unsafe { sys::SetupDiDestroyDeviceInfoList(devs) };
        return Err(ERROR_DEVICE_NOT_AVAILABLE);
    };
    let key = unsafe {
        sys::SetupDiOpenDevRegKey(devs, &mut target, DICS_FLAG_GLOBAL, 0, DIREG_DRV, access)
    };
    unsafe { sys::SetupDiDestroyDeviceInfoList(devs) };
    if key == INVALID_HANDLE_VALUE || key.is_null() {
        return Err(unsafe { sys::GetLastError() });
    }
    Ok(ScopedKey(key))
}

fn query_reg_value(key: HKEY, name: &str, max_bytes: usize) -> Result<RegistryValue, DWORD> {
    let name_w = to_wide(name);
    let mut vtype = 0u32;
    let mut size = 0u32;
    let status = unsafe { sys::RegQueryValueExW(key, name_w.as_ptr(), null_mut(), &mut vtype, null_mut(), &mut size) };
    if status == ERROR_FILE_NOT_FOUND as LSTATUS {
        return Ok(RegistryValue::default());
    }
    if status != ERROR_SUCCESS as LSTATUS {
        return Err(status as DWORD);
    }
    if (size as usize) > max_bytes {
        return Err(ERROR_MORE_DATA);
    }
    let mut data = vec![0u8; size as usize];
    if size > 0 {
        let status2 = unsafe {
            sys::RegQueryValueExW(key, name_w.as_ptr(), null_mut(), &mut vtype, data.as_mut_ptr(), &mut size)
        };
        if status2 != ERROR_SUCCESS as LSTATUS {
            return Err(status2 as DWORD);
        }
        data.truncate(size as usize);
    }
    Ok(RegistryValue {
        exists: true,
        value_type: vtype,
        data,
    })
}

fn apply_reg_value(key: HKEY, name: &str, value: &RegistryValue) -> Result<(), DWORD> {
    let name_w = to_wide(name);
    let status = if !value.exists {
        let s = unsafe { sys::RegDeleteValueW(key, name_w.as_ptr()) };
        if s == ERROR_FILE_NOT_FOUND as LSTATUS {
            ERROR_SUCCESS as LSTATUS
        } else {
            s
        }
    } else {
        unsafe {
            sys::RegSetValueExW(
                key,
                name_w.as_ptr(),
                0,
                value.value_type,
                if value.data.is_empty() { null() } else { value.data.as_ptr() },
                value.data.len() as DWORD,
            )
        }
    };
    if status != ERROR_SUCCESS as LSTATUS {
        return Err(status as DWORD);
    }
    Ok(())
}

fn open_backup_key(create: bool) -> Result<ScopedKey, DWORD> {
    let subkey_w = to_wide(BACKUP_SUBKEY);
    let mut key: HKEY = null_mut();
    let sam = KEY_READ | KEY_WRITE | KEY_WOW64_64KEY;
    let status = if create {
        unsafe {
            sys::RegCreateKeyExW(
                HKEY_LOCAL_MACHINE,
                subkey_w.as_ptr(),
                0,
                null_mut(),
                REG_OPTION_NON_VOLATILE,
                sam,
                null(),
                &mut key,
                null_mut(),
            )
        }
    } else {
        unsafe { sys::RegOpenKeyExW(HKEY_LOCAL_MACHINE, subkey_w.as_ptr(), 0, sam, &mut key) }
    };
    if status != ERROR_SUCCESS as LSTATUS {
        return Err(status as DWORD);
    }
    Ok(ScopedKey(key))
}

fn write_backup(backup_key: HKEY, spec: &RegistrationSpec, backup: &Backup) -> Result<(), DWORD> {
    let encoded = encode_backup(backup).ok_or(ERROR_INVALID_DATA)?;
    let val = RegistryValue {
        exists: true,
        value_type: REG_BINARY,
        data: encoded,
    };
    apply_reg_value(backup_key, spec.backup_name, &val)?;
    let flushed = unsafe { sys::RegFlushKey(backup_key) };
    if flushed != ERROR_SUCCESS as LSTATUS {
        return Err(flushed as DWORD);
    }
    Ok(())
}

fn read_backup(backup_key: HKEY, spec: &RegistrationSpec) -> Result<Option<Backup>, DWORD> {
    let raw = query_reg_value(backup_key, spec.backup_name, MAXIMUM_BACKUP_BYTES)?;
    if !raw.exists {
        return Ok(None);
    }
    if raw.value_type != REG_BINARY {
        return Err(ERROR_INVALID_DATA);
    }
    let parsed = decode_backup(&raw.data).ok_or(ERROR_INVALID_DATA)?;
    Ok(Some(parsed))
}

fn restore_values(driver_key: HKEY, spec: &RegistrationSpec, originals: &[RegistryValue; 3]) -> Result<(), DWORD> {
    for (name, val) in spec.values.iter().zip(originals.iter()) {
        apply_reg_value(driver_key, name, val)?;
    }
    let flushed = unsafe { sys::RegFlushKey(driver_key) };
    if flushed != ERROR_SUCCESS as LSTATUS {
        return Err(flushed as DWORD);
    }
    Ok(())
}

pub fn register_icd(icd_path: &str, architecture: Architecture) -> Result<String, DWORD> {
    let _lock = ScopedMutex::acquire()?;
    let (canonical, digest) = validate_protected_icd_path(icd_path, architecture)?;
    let driver_key = open_unique_lightning_driver_key(KEY_QUERY_VALUE | KEY_SET_VALUE)?;
    let backup_key = open_backup_key(true)?;
    let spec = registration_spec(architecture);

    let canonical_u16: Vec<u16> = canonical.encode_utf16().collect();
    let existing_backup = read_backup(backup_key.0, spec)?;

    // Idempotence check if already committed with matching path + digest.
    let originals = if let Some(prev) = existing_backup {
        if prev.phase == 1 && prev.owned_path == canonical_u16 && prev.digest == digest {
            let current_driver = query_reg_value(driver_key.0, spec.values[0], MAXIMUM_VALUE_BYTES)?;
            if current_driver.exists
                && current_driver.value_type == REG_SZ
                && decode_string(&current_driver.data).as_deref() == Some(canonical_u16.as_slice())
            {
                return Ok(canonical);
            }
        }
        prev.original
    } else {
        [
            query_reg_value(driver_key.0, spec.values[0], MAXIMUM_VALUE_BYTES)?,
            query_reg_value(driver_key.0, spec.values[1], MAXIMUM_VALUE_BYTES)?,
            query_reg_value(driver_key.0, spec.values[2], MAXIMUM_VALUE_BYTES)?,
        ]
    };

    // Phase 0: durably persist original values before mutating driver key.
    let mut backup = Backup {
        phase: 0,
        owned_path: canonical_u16.clone(),
        digest,
        original: originals.clone(),
    };
    write_backup(backup_key.0, spec, &backup)?;

    let mut path_bytes = Vec::with_capacity((canonical_u16.len() + 1) * 2);
    for unit in &canonical_u16 {
        path_bytes.extend_from_slice(&unit.to_le_bytes());
    }
    path_bytes.extend_from_slice(&0u16.to_le_bytes());

    let desired = [
        RegistryValue {
            exists: true,
            value_type: REG_SZ,
            data: path_bytes,
        },
        RegistryValue {
            exists: true,
            value_type: REG_DWORD,
            data: ICD_VERSION.to_le_bytes().to_vec(),
        },
        RegistryValue {
            exists: true,
            value_type: REG_DWORD,
            data: ICD_FLAGS.to_le_bytes().to_vec(),
        },
    ];

    if let Err(err) = restore_values(driver_key.0, spec, &desired) {
        let _ = restore_values(driver_key.0, spec, &originals);
        let _ = apply_reg_value(backup_key.0, spec.backup_name, &RegistryValue::default());
        return Err(err);
    }

    // Phase 1: commit durable backup record.
    backup.phase = 1;
    if let Err(err) = write_backup(backup_key.0, spec, &backup) {
        let _ = restore_values(driver_key.0, spec, &originals);
        return Err(err);
    }
    Ok(canonical)
}

pub fn unregister_icd(architecture: Architecture) -> Result<(), DWORD> {
    let _lock = ScopedMutex::acquire()?;
    let driver_key = open_unique_lightning_driver_key(KEY_QUERY_VALUE | KEY_SET_VALUE)?;
    let backup_key = open_backup_key(false)?;
    let spec = registration_spec(architecture);
    let Some(backup) = read_backup(backup_key.0, spec)? else {
        return Err(ERROR_NOT_FOUND);
    };
    restore_values(driver_key.0, spec, &backup.original)?;
    apply_reg_value(backup_key.0, spec.backup_name, &RegistryValue::default())?;
    let flushed = unsafe { sys::RegFlushKey(backup_key.0) };
    if flushed != ERROR_SUCCESS as LSTATUS {
        return Err(flushed as DWORD);
    }
    Ok(())
}
