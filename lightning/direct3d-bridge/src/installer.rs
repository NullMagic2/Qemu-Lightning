//! Module: lightning.direct3d_bridge.installer
//! Purpose: Pure-Rust replacement for `Install-Legacy3D.ps1`.
//! Created: 2026-12-25
//! Architecture: Verifies `manifest.json` SHA-256 digests with `lightning_protocol::sha256`,
//! locates the single `PCI\VEN_1234&DEV_11F1*` display adapter class key in the Windows registry,
//! backs up and atomically updates or rolls back `UserModeDriverNameWow` (`REG_MULTI_SZ`) and
//! `VulkanDriverNameWow` (`REG_SZ`), copies payload files to `%ProgramData%\QemuLightning\Legacy3D\<version>`,
//! and locks directory ACLs (SYSTEM/Admins FullControl, Users ReadAndExecute; `logs`/`shader-cache` Users Modify).

use core::ptr;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::packaging::{copy_file, fail, quote_json, sha256_file, validate_safe_rel_path};
use crate::win_ffi::*;

/// SDDL for the legacy runtime root: protected DACL, SYSTEM & Built-in Admins FullControl,
/// Built-in Users ReadAndExecute (inherited by files/subdirs).
pub const SDDL_ROOT_READONLY: &str = "D:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)";
/// SDDL for writable runtime subdirectories (`logs`, `shader-cache`): Users get Modify (`0x1301bf`).
pub const SDDL_WRITABLE_SUBDIR: &str = "D:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1301bf;;;BU)";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ManifestEntry {
    pub path: String,
    pub sha256: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LegacyManifest {
    pub version: String,
    pub files: Vec<ManifestEntry>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RegistryBackup {
    pub class_key: String,
    pub target_root: String,
    pub user_mode_driver_name_wow: Option<Vec<String>>,
    pub vulkan_driver_name_wow: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstallerConfig {
    pub rollback: bool,
    pub package_root: PathBuf,
    pub target_root: Option<PathBuf>,
    pub backup_path: Option<PathBuf>,
}

/// Parse CLI flags compatible with both PowerShell-style (`-Rollback`) and POSIX-style (`--rollback`).
pub fn parse_args(args: &[String], default_package_root: PathBuf) -> io::Result<InstallerConfig> {
    let mut rollback = false;
    let mut package_root = default_package_root;
    let mut target_root = None;
    let mut backup_path = None;
    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg.to_ascii_lowercase().as_str() {
            "-rollback" | "--rollback" => rollback = true,
            "-packageroot" | "--package-root" => {
                i += 1;
                package_root = PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| fail("Missing value for --package-root"))?,
                );
            }
            "-targetroot" | "--target-root" => {
                i += 1;
                target_root = Some(PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| fail("Missing value for --target-root"))?,
                ));
            }
            "-backuppath" | "--backup-path" => {
                i += 1;
                backup_path = Some(PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| fail("Missing value for --backup-path"))?,
                ));
            }
            "-h" | "--help" => {
                return Err(fail(
                    "Usage: Install-Legacy3D.exe [--rollback] [--package-root DIR] [--target-root DIR] [--backup-path FILE]",
                ));
            }
            other => return Err(fail(format!("Unknown argument: {other}"))),
        }
        i += 1;
    }
    Ok(InstallerConfig {
        rollback,
        package_root,
        target_root,
        backup_path,
    })
}

/// Parse a JSON string literal starting right after its opening `"`, returning `(unescaped, rest)`.
fn parse_json_str(mut s: &str) -> io::Result<(String, &str)> {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Ok((out, chars.as_str())),
            '\\' => match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('/') => out.push('/'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('u') => {
                    let hex: String = chars.by_ref().take(4).collect();
                    let code = u32::from_str_radix(&hex, 16)
                        .map_err(|_| fail("Invalid \\u escape in JSON"))?;
                    out.push(char::from_u32(code).ok_or_else(|| fail("Invalid Unicode scalar"))?);
                }
                _ => return Err(fail("Invalid escape sequence in JSON")),
            },
            other => out.push(other),
        }
    }
    s = "";
    let _ = s;
    Err(fail("Unterminated JSON string"))
}

fn find_json_string_field(text: &str, key: &str) -> io::Result<Option<String>> {
    let needle = format!("\"{key}\"");
    let Some(pos) = text.find(&needle) else {
        return Ok(None);
    };
    let rest = text[pos + needle.len()..].trim_start();
    let rest = rest
        .strip_prefix(':')
        .ok_or_else(|| fail(format!("Malformed JSON field {key}")))?
        .trim_start();
    if rest.starts_with("null") {
        return Ok(None);
    }
    let rest = rest
        .strip_prefix('"')
        .ok_or_else(|| fail(format!("Expected string for JSON field {key}")))?;
    let (val, _) = parse_json_str(rest)?;
    Ok(Some(val))
}

fn find_json_string_array_field(text: &str, key: &str) -> io::Result<Option<Vec<String>>> {
    let needle = format!("\"{key}\"");
    let Some(pos) = text.find(&needle) else {
        return Ok(None);
    };
    let rest = text[pos + needle.len()..].trim_start();
    let rest = rest
        .strip_prefix(':')
        .ok_or_else(|| fail(format!("Malformed JSON field {key}")))?
        .trim_start();
    if rest.starts_with("null") {
        return Ok(None);
    }
    let mut cur = rest
        .strip_prefix('[')
        .ok_or_else(|| fail(format!("Expected array for JSON field {key}")))?;
    let mut items = Vec::new();
    loop {
        cur = cur.trim_start();
        if let Some(after) = cur.strip_prefix(']') {
            let _ = after;
            break;
        }
        let after_q = cur
            .strip_prefix('"')
            .ok_or_else(|| fail(format!("Expected string element in {key}")))?;
        let (val, rem) = parse_json_str(after_q)?;
        items.push(val);
        cur = rem.trim_start();
        if let Some(after_comma) = cur.strip_prefix(',') {
            cur = after_comma;
        }
    }
    Ok(Some(items))
}

/// Parse the legacy package `manifest.json` written by `package_legacy_runtime`.
pub fn parse_manifest_json(text: &str) -> io::Result<LegacyManifest> {
    let version = match find_json_string_field(text, "runtime_id")? {
        Some(v) => v,
        None => find_json_string_field(text, "version")?
            .ok_or_else(|| fail("manifest.json missing runtime_id/version"))?,
    };
    let files_pos = text
        .find("\"files\"")
        .ok_or_else(|| fail("manifest.json missing files array"))?;
    let arr_start = text[files_pos..]
        .find('[')
        .ok_or_else(|| fail("manifest.json malformed files array"))?
        + files_pos
        + 1;
    let mut cur = &text[arr_start..];
    let mut files = Vec::new();
    while let Some(obj_start) = cur.find('{') {
        let after_open = &cur[obj_start + 1..];
        let obj_end = after_open
            .find('}')
            .ok_or_else(|| fail("Unterminated object in manifest.json"))?;
        let obj = &after_open[..obj_end];
        let path = find_json_string_field(obj, "path")?
            .ok_or_else(|| fail("manifest.json entry missing path"))?;
        let sha256 = find_json_string_field(obj, "sha256")?
            .ok_or_else(|| fail("manifest.json entry missing sha256"))?;
        files.push(ManifestEntry { path, sha256 });
        cur = &after_open[obj_end + 1..];
        if cur.trim_start().starts_with(']') {
            break;
        }
    }
    if files.is_empty() {
        return Err(fail("manifest.json contains no payload entries"));
    }
    Ok(LegacyManifest { version, files })
}

/// Verify every file listed in `manifest.json` against its SHA-256 digest on disk.
pub fn verify_package_manifest(package_root: &Path) -> io::Result<LegacyManifest> {
    let manifest_path = package_root.join("manifest.json");
    let text = fs::read_to_string(&manifest_path)?;
    let manifest = parse_manifest_json(&text)?;
    for entry in &manifest.files {
        validate_safe_rel_path(Path::new(&entry.path))?;
        let file_path = package_root.join(&entry.path);
        if !file_path.is_file() {
            return Err(fail(format!("Missing payload file: {}", entry.path)));
        }
        let actual = sha256_file(&file_path)?;
        if !actual.eq_ignore_ascii_case(&entry.sha256) {
            return Err(fail(format!("SHA-256 mismatch for {}", entry.path)));
        }
    }
    Ok(manifest)
}

/// Serialize `RegistryBackup` to clean JSON.
pub fn serialize_backup(backup: &RegistryBackup) -> String {
    let umd = match &backup.user_mode_driver_name_wow {
        Some(list) => format!(
            "[{}]",
            list.iter().map(|s| quote_json(s)).collect::<Vec<_>>().join(",")
        ),
        None => "null".to_owned(),
    };
    let vk = match &backup.vulkan_driver_name_wow {
        Some(s) => quote_json(s),
        None => "null".to_owned(),
    };
    format!(
        "{{\n  \"ClassKey\": {},\n  \"TargetRoot\": {},\n  \"UserModeDriverNameWow\": {},\n  \"VulkanDriverNameWow\": {}\n}}\n",
        quote_json(&backup.class_key),
        quote_json(&backup.target_root),
        umd,
        vk,
    )
}

/// Deserialize `RegistryBackup` from JSON.
pub fn parse_backup(text: &str) -> io::Result<RegistryBackup> {
    let class_key = find_json_string_field(text, "ClassKey")?
        .ok_or_else(|| fail("Backup missing ClassKey"))?;
    let target_root = find_json_string_field(text, "TargetRoot")?
        .ok_or_else(|| fail("Backup missing TargetRoot"))?;
    let user_mode_driver_name_wow =
        find_json_string_array_field(text, "UserModeDriverNameWow")?;
    let vulkan_driver_name_wow = find_json_string_field(text, "VulkanDriverNameWow")?;
    Ok(RegistryBackup {
        class_key,
        target_root,
        user_mode_driver_name_wow,
        vulkan_driver_name_wow,
    })
}

/// Encode strings as Windows `REG_MULTI_SZ` UTF-16LE bytes (NUL-separated, double-NUL terminated).
pub fn encode_reg_multi_sz(values: &[String]) -> Vec<u8> {
    let mut words: Vec<u16> = Vec::new();
    for v in values {
        words.extend(v.encode_utf16());
        words.push(0);
    }
    words.push(0);
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// Decode Windows `REG_MULTI_SZ` UTF-16LE bytes into non-empty strings.
pub fn decode_reg_multi_sz(bytes: &[u8]) -> Vec<String> {
    let words: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    words
        .split(|&w| w == 0)
        .filter(|s| !s.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

/// Encode a single string as Windows `REG_SZ` UTF-16LE bytes (NUL-terminated).
pub fn encode_reg_sz(value: &str) -> Vec<u8> {
    to_wide(value)
        .iter()
        .flat_map(|w| w.to_le_bytes())
        .collect()
}

/// Locate the single `PCI\VEN_1234&DEV_11F1*` display adapter class subkey under
/// `HKLM\SYSTEM\CurrentControlSet\Control\Class\<Driver>`.
pub fn find_lightning_display_class_key() -> io::Result<String> {
    unsafe {
        let enum_pci = to_wide("SYSTEM\\CurrentControlSet\\Enum\\PCI");
        let mut pci_key: HKEY = ptr::null_mut();
        if sys::RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            enum_pci.as_ptr(),
            0,
            KEY_ENUMERATE_SUB_KEYS,
            &mut pci_key,
        ) != ERROR_SUCCESS
        {
            return Err(fail("Unable to open HKLM\\SYSTEM\\CurrentControlSet\\Enum\\PCI"));
        }

        let mut matches = Vec::new();
        let mut dev_idx = 0u32;
        loop {
            let mut name_buf = [0u16; 256];
            let mut name_len = name_buf.len() as DWORD;
            let st = sys::RegEnumKeyExW(
                pci_key,
                dev_idx,
                name_buf.as_mut_ptr(),
                &mut name_len,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            );
            if st == ERROR_NO_MORE_ITEMS {
                break;
            }
            dev_idx += 1;
            if st != ERROR_SUCCESS {
                continue;
            }
            let dev_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            if !dev_name.to_ascii_uppercase().starts_with("VEN_1234&DEV_11F1") {
                continue;
            }
            let dev_path = format!("SYSTEM\\CurrentControlSet\\Enum\\PCI\\{dev_name}");
            let mut dev_key: HKEY = ptr::null_mut();
            if sys::RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                to_wide(&dev_path).as_ptr(),
                0,
                KEY_ENUMERATE_SUB_KEYS,
                &mut dev_key,
            ) != ERROR_SUCCESS
            {
                continue;
            }
            let mut inst_idx = 0u32;
            loop {
                let mut ibuf = [0u16; 256];
                let mut ilen = ibuf.len() as DWORD;
                let ist = sys::RegEnumKeyExW(
                    dev_key,
                    inst_idx,
                    ibuf.as_mut_ptr(),
                    &mut ilen,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                );
                if ist == ERROR_NO_MORE_ITEMS {
                    break;
                }
                inst_idx += 1;
                if ist != ERROR_SUCCESS {
                    continue;
                }
                let inst_name = String::from_utf16_lossy(&ibuf[..ilen as usize]);
                let inst_path = format!("{dev_path}\\{inst_name}");
                if let Some(driver_rel) = reg_read_sz(&inst_path, "Driver")? {
                    let class_path =
                        format!("SYSTEM\\CurrentControlSet\\Control\\Class\\{driver_rel}");
                    if !matches.contains(&class_path) {
                        matches.push(class_path);
                    }
                }
            }
            sys::RegCloseKey(dev_key);
        }
        sys::RegCloseKey(pci_key);

        if matches.len() != 1 {
            return Err(fail(format!(
                "Expected one Lightning display adapter, found {}",
                matches.len()
            )));
        }
        Ok(matches.remove(0))
    }
}

fn reg_read_raw(subkey: &str, value_name: &str) -> io::Result<Option<(DWORD, Vec<u8>)>> {
    unsafe {
        let mut hkey: HKEY = ptr::null_mut();
        let st = sys::RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            to_wide(subkey).as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        );
        if st != ERROR_SUCCESS {
            return Err(fail(format!("Cannot open registry key HKLM\\{subkey} (err {st})")));
        }
        let wval = to_wide(value_name);
        let mut val_type = 0u32;
        let mut size = 0u32;
        let q1 = sys::RegQueryValueExW(
            hkey,
            wval.as_ptr(),
            ptr::null_mut(),
            &mut val_type,
            ptr::null_mut(),
            &mut size,
        );
        if q1 == ERROR_FILE_NOT_FOUND {
            sys::RegCloseKey(hkey);
            return Ok(None);
        }
        if q1 != ERROR_SUCCESS {
            sys::RegCloseKey(hkey);
            return Err(fail(format!("Failed querying {value_name} (err {q1})")));
        }
        let mut buf = vec![0u8; size as usize];
        let q2 = sys::RegQueryValueExW(
            hkey,
            wval.as_ptr(),
            ptr::null_mut(),
            &mut val_type,
            buf.as_mut_ptr(),
            &mut size,
        );
        sys::RegCloseKey(hkey);
        if q2 != ERROR_SUCCESS {
            return Err(fail(format!("Failed reading {value_name} (err {q2})")));
        }
        buf.truncate(size as usize);
        Ok(Some((val_type, buf)))
    }
}

fn reg_read_sz(subkey: &str, value_name: &str) -> io::Result<Option<String>> {
    Ok(reg_read_raw(subkey, value_name)?.map(|(_, bytes)| {
        let words: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        from_wide_nul(&words)
    }))
}

fn reg_read_multi_sz(subkey: &str, value_name: &str) -> io::Result<Option<Vec<String>>> {
    Ok(reg_read_raw(subkey, value_name)?.map(|(_, bytes)| decode_reg_multi_sz(&bytes)))
}

fn reg_write_value(subkey: &str, value_name: &str, val_type: DWORD, data: &[u8]) -> io::Result<()> {
    unsafe {
        let mut hkey: HKEY = ptr::null_mut();
        let st = sys::RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            to_wide(subkey).as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        );
        if st != ERROR_SUCCESS {
            return Err(fail(format!("Cannot open HKLM\\{subkey} for write (err {st})")));
        }
        let wval = to_wide(value_name);
        let wst = sys::RegSetValueExW(
            hkey,
            wval.as_ptr(),
            0,
            val_type,
            data.as_ptr(),
            data.len() as DWORD,
        );
        sys::RegCloseKey(hkey);
        if wst != ERROR_SUCCESS {
            return Err(fail(format!("Failed writing {value_name} (err {wst})")));
        }
        Ok(())
    }
}

fn reg_delete_value(subkey: &str, value_name: &str) -> io::Result<()> {
    unsafe {
        let mut hkey: HKEY = ptr::null_mut();
        let st = sys::RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            to_wide(subkey).as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        );
        if st != ERROR_SUCCESS {
            return Err(fail(format!("Cannot open HKLM\\{subkey} for delete (err {st})")));
        }
        let dst = sys::RegDeleteValueW(hkey, to_wide(value_name).as_ptr());
        sys::RegCloseKey(hkey);
        if dst != ERROR_SUCCESS && dst != ERROR_FILE_NOT_FOUND {
            return Err(fail(format!("Failed deleting {value_name} (err {dst})")));
        }
        Ok(())
    }
}

/// Apply a protected Windows SDDL DACL to a directory path.
pub fn apply_directory_sddl(path: &Path, sddl: &str) -> io::Result<()> {
    unsafe {
        let mut sd: *mut core::ffi::c_void = ptr::null_mut();
        let ok = sys::ConvertStringSecurityDescriptorToSecurityDescriptorW(
            to_wide(sddl).as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            ptr::null_mut(),
        );
        if ok == 0 || sd.is_null() {
            return Err(fail(format!(
                "ConvertStringSecurityDescriptorToSecurityDescriptorW failed for {}",
                path.display()
            )));
        }
        let mut present: BOOL = 0;
        let mut dacl: *mut core::ffi::c_void = ptr::null_mut();
        let mut defaulted: BOOL = 0;
        let got = sys::GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted);
        let mut wpath = to_wide(&path.to_string_lossy());
        let rc = if got != 0 && present != 0 {
            sys::SetNamedSecurityInfoW(
                wpath.as_mut_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                dacl,
                ptr::null_mut(),
            )
        } else {
            ERROR_FILE_NOT_FOUND as DWORD
        };
        sys::LocalFree(sd);
        if rc != ERROR_SUCCESS as DWORD {
            return Err(fail(format!(
                "SetNamedSecurityInfoW failed for {} (err {rc})",
                path.display()
            )));
        }
        Ok(())
    }
}

/// Execute install or rollback workflow (native 64-bit elevated Windows).
pub fn execute(config: &InstallerConfig) -> io::Result<()> {
    if !cfg!(windows) || cfg!(target_pointer_width = "32") {
        return Err(fail(
            "Install-Legacy3D must run as a 64-bit process inside the Windows guest.",
        ));
    }
    if unsafe { sys::IsUserAnAdmin() } == 0 {
        return Err(fail("Administrator elevation is required."));
    }

    let manifest = verify_package_manifest(&config.package_root)?;
    let program_data = std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".to_owned());
    let target_root = config.target_root.clone().unwrap_or_else(|| {
        PathBuf::from(program_data)
            .join("QemuLightning")
            .join("Legacy3D")
            .join(&manifest.version)
    });
    let backup_path = config
        .backup_path
        .clone()
        .unwrap_or_else(|| target_root.join("registration-backup.json"));

    if config.rollback {
        let backup = parse_backup(&fs::read_to_string(&backup_path)?)?;
        match &backup.user_mode_driver_name_wow {
            Some(list) => reg_write_value(
                &backup.class_key,
                "UserModeDriverNameWow",
                REG_MULTI_SZ,
                &encode_reg_multi_sz(list),
            )?,
            None => reg_delete_value(&backup.class_key, "UserModeDriverNameWow")?,
        }
        match &backup.vulkan_driver_name_wow {
            Some(val) => reg_write_value(
                &backup.class_key,
                "VulkanDriverNameWow",
                REG_SZ,
                &encode_reg_sz(val),
            )?,
            None => reg_delete_value(&backup.class_key, "VulkanDriverNameWow")?,
        }
        println!("Restored WOW64 Lightning adapter registration from {}", backup_path.display());
        return Ok(());
    }

    let class_key = find_lightning_display_class_key()?;
    fs::create_dir_all(&target_root)?;
    if !backup_path.exists() {
        let backup = RegistryBackup {
            class_key: class_key.clone(),
            target_root: target_root.display().to_string(),
            user_mode_driver_name_wow: reg_read_multi_sz(&class_key, "UserModeDriverNameWow")?,
            vulkan_driver_name_wow: reg_read_sz(&class_key, "VulkanDriverNameWow")?,
        };
        fs::write(&backup_path, serialize_backup(&backup))?;
    }

    for entry in &manifest.files {
        copy_file(
            &config.package_root.join(&entry.path),
            &target_root.join(&entry.path),
        )?;
    }
    copy_file(
        &config.package_root.join("manifest.json"),
        &target_root.join("manifest.json"),
    )?;
    for sub in ["logs", "shader-cache"] {
        fs::create_dir_all(target_root.join(sub))?;
    }
    apply_directory_sddl(&target_root, SDDL_ROOT_READONLY)?;
    for sub in ["logs", "shader-cache"] {
        apply_directory_sddl(&target_root.join(sub), SDDL_WRITABLE_SUBDIR)?;
    }

    let x86_root = target_root.join("x86");
    let umd = x86_root.join("QemuLightningD3D10.dll").display().to_string();
    let icd_json = x86_root.join("QemuLightningVulkan.json").display().to_string();
    reg_write_value(
        &class_key,
        "UserModeDriverNameWow",
        REG_MULTI_SZ,
        &encode_reg_multi_sz(&[umd.clone(), umd]),
    )?;
    reg_write_value(
        &class_key,
        "VulkanDriverNameWow",
        REG_SZ,
        &encode_reg_sz(&icd_json),
    )?;
    println!("Installed Qemu-Lightning Legacy 3D runtime to {}", target_root.display());
    println!("Registration backup: {}", backup_path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_verifies_package_manifest_end_to_end() {
        let dir = std::env::temp_dir().join(format!("ql-legacy-inst-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("x86")).unwrap();
        fs::write(dir.join("x86/d3d8.dll"), b"fake-dll").unwrap();
        let hash = sha256_file(&dir.join("x86/d3d8.dll")).unwrap();
        let manifest_json = format!(
            "{{\n  \"version\": \"0.1.0-test\",\n  \"files\": [\n    {{\"path\": \"x86/d3d8.dll\", \"sha256\": \"{hash}\"}}\n  ]\n}}\n"
        );
        fs::write(dir.join("manifest.json"), &manifest_json).unwrap();
        let parsed = verify_package_manifest(&dir).unwrap();
        assert_eq!(parsed.version, "0.1.0-test");
        assert_eq!(parsed.files.len(), 1);

        // Tampering with payload must fail SHA-256 verification.
        fs::write(dir.join("x86/d3d8.dll"), b"tampered").unwrap();
        assert!(verify_package_manifest(&dir).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_serialization_and_reg_multi_sz_roundtrip() {
        let b = RegistryBackup {
            class_key: "SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968}\\0001".to_owned(),
            target_root: "C:\\ProgramData\\QemuLightning\\Legacy3D\\0.1".to_owned(),
            user_mode_driver_name_wow: Some(vec![
                "C:\\x86\\a.dll".to_owned(),
                "C:\\x86\\b.dll".to_owned(),
            ]),
            vulkan_driver_name_wow: Some("C:\\x86\\icd.json".to_owned()),
        };
        let json = serialize_backup(&b);
        assert_eq!(parse_backup(&json).unwrap(), b);

        let multi = encode_reg_multi_sz(b.user_mode_driver_name_wow.as_ref().unwrap());
        assert_eq!(
            decode_reg_multi_sz(&multi),
            vec!["C:\\x86\\a.dll".to_owned(), "C:\\x86\\b.dll".to_owned()]
        );
    }

    #[test]
    fn cli_parser_handles_powershell_and_posix_flags() {
        let args: Vec<String> = [
            "-Rollback",
            "--package-root",
            "C:\\pkg",
            "-TargetRoot",
            "C:\\dst",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        let cfg = parse_args(&args, PathBuf::from(".")).unwrap();
        assert!(cfg.rollback);
        assert_eq!(cfg.package_root, PathBuf::from("C:\\pkg"));
        assert_eq!(cfg.target_root, Some(PathBuf::from("C:\\dst")));
    }
}
