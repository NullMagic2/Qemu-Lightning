//! Module: lightning.graphics_driver.installer
//! Purpose: Pure-Rust 64-bit Windows graphics driver installer and self-extracting package engine.
//! Created: 2026-12-25
//! Architecture: Replaces `Install-QemuLightning.ps1` (448 L PowerShell) and `setup.nsi` (114 L NSIS)
//! with a single native 64-bit Rust installer. Eliminates WOW64 32-bit `pnputil.exe` redirection,
//! PowerShell encoding pitfalls, and `makensis` dependency. Also embeds/extracts `QLPKG001` trailing
//! payloads so `setup.exe` is a single self-contained native binary.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const HARDWARE_ID: &str = "PCI\\VEN_1234&DEV_11F1";
pub const SERVICE_NAME: &str = "QemuLightningGraphics";
pub const SINGLE_DISPLAY_FILE: &str = "QemuLightningSingleDisplay.exe";
pub const CERTIFICATE_SUBJECT: &str = "CN=Qemu Lightning development driver signing";
pub const INF2CAT_TARGETS: &str = "10_GE_X64,10_25H2_X64";
pub const REBOOT_EXIT_CODE: i32 = 3010;
pub const NO_CHANGE_EXIT_CODE: i32 = 259;

pub const PAYLOAD_FILES: &[&str] = &[
    "QemuLightningGraphics.sys",
    "QemuLightningGraphics.inf",
    "QemuLightningVulkan.dll",
    "QemuLightningVulkan.json",
    "QemuLightningD3D10.dll",
    "QemuLightningD3D12Bootstrap.dll",
    "QemuLightningShader.dll",
    "vulkan-1.dll",
];

pub const SIGNED_FILES: &[&str] = &[
    "QemuLightningGraphics.sys",
    "QemuLightningVulkan.dll",
    "QemuLightningD3D10.dll",
    "QemuLightningD3D12Bootstrap.dll",
    "QemuLightningShader.dll",
    "vulkan-1.dll",
];

pub const WOW_PAYLOAD_FILES: &[&str] = &[
    "QemuLightningD3D10-x86.dll",
    "QemuLightningVulkan-x86.dll",
    "QemuLightningVulkan-x86.json",
    "vulkan-1-x86.dll",
];

pub const APPLICATION_FILES: &[&str] = &["direct3d/d3d11.dll", "direct3d/dxgi.dll"];

/// Trailing self-extracting bundle footer magic (`"QLPKG001"`).
pub const SFX_MAGIC: &[u8; 8] = b"QLPKG001";
const SFX_FOOTER_LEN: usize = 16; // u64 archive_offset + [u8; 8] SFX_MAGIC

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub package_root: Option<PathBuf>,
    pub wdk_tools: Option<PathBuf>,
    pub application_dir: Option<PathBuf>,
    pub enable_test_signing: bool,
    pub check_only: bool,
    pub uninstall: bool,
}

impl Options {
    pub fn parse<I, S>(args: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut opts = Self::default();
        let mut iter = args.into_iter();
        while let Some(arg) = iter.next() {
            match arg.as_ref() {
                "--package-root" | "-PackageRoot" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "Missing value for --package-root".to_owned())?;
                    opts.package_root = Some(PathBuf::from(val.as_ref()));
                }
                "--wdk-tools" | "-WdkTools" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "Missing value for --wdk-tools".to_owned())?;
                    opts.wdk_tools = Some(PathBuf::from(val.as_ref()));
                }
                "--application-dir" | "-ApplicationDirectory" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "Missing value for --application-dir".to_owned())?;
                    opts.application_dir = Some(PathBuf::from(val.as_ref()));
                }
                "--enable-test-signing" | "-EnableTestSigning" => opts.enable_test_signing = true,
                "--check-only" | "-CheckOnly" => opts.check_only = true,
                "--uninstall" | "-Uninstall" => opts.uninstall = true,
                "--help" | "-h" => {
                    return Err(USAGE.to_owned());
                }
                other => return Err(format!("Unknown argument: {other}")),
            }
        }
        Ok(opts)
    }
}

pub const USAGE: &str = "\
Usage: QemuLightningDriverInstall.exe [OPTIONS]
  --package-root <DIR>        Directory containing driver files (defaults to self/EXE directory)
  --wdk-tools <DIR>           Optional directory containing signtool.exe / Inf2Cat.exe
  --application-dir <DIR>     Copy optional direct3d/d3d11.dll & dxgi.dll beside an app
  --enable-test-signing       Turn on Windows test signing if disabled (exits 3010 for reboot)
  --check-only                Report package, test-signing, and adapter state as JSON
  --uninstall                 Remove installed QemuLightningGraphics OEM driver packages";

/// Parse `DriverVer = MM/DD/YYYY, X.Y.Z.W` from `QemuLightningGraphics.inf`.
pub fn parse_inf_driver_version(inf_text: &str) -> Option<String> {
    for line in inf_text.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("DriverVer") else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let (_, ver_part) = rest.split_once(',')?;
        let ver = ver_part
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        if !ver.is_empty() {
            return Some(ver.to_owned());
        }
    }
    None
}

/// Validate a relative bundle path so extraction cannot escape `dest`.
pub fn validate_bundle_relpath(rel: &str) -> Result<PathBuf, String> {
    if rel.is_empty() || rel.starts_with('/') || rel.starts_with('\\') || rel.contains(':') {
        return Err(format!("Invalid relative bundle path: {rel}"));
    }
    let mut out = PathBuf::new();
    for segment in rel.split(['/', '\\']) {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(format!("Unsafe relative bundle path: {rel}"));
        }
        out.push(segment);
    }
    Ok(out)
}

/// Append a `QLPKG001` self-extracting payload archive to a copy of `stub_exe` -> `output_exe`.
/// Format: `<stub_exe><u32 file_count>[<u32 path_len><utf8 path><u64 data_len><bytes>...]<u64 archive_offset><"QLPKG001">`.
pub fn pack_self_extracting(
    stub_exe: &Path,
    files: &[(&Path, &str)],
    output_exe: &Path,
) -> io::Result<()> {
    use io::Write;
    let stub = fs::read(stub_exe)?;
    let archive_offset = stub.len() as u64;
    let mut out = fs::File::create(output_exe)?;
    out.write_all(&stub)?;
    out.write_all(&(files.len() as u32).to_le_bytes())?;
    for (src, rel) in files {
        validate_bundle_relpath(rel).map_err(io::Error::other)?;
        let data = fs::read(src)?;
        let rel_bytes = rel.as_bytes();
        out.write_all(&(rel_bytes.len() as u32).to_le_bytes())?;
        out.write_all(rel_bytes)?;
        out.write_all(&(data.len() as u64).to_le_bytes())?;
        out.write_all(&data)?;
    }
    out.write_all(&archive_offset.to_le_bytes())?;
    out.write_all(SFX_MAGIC)?;
    out.flush()
}

/// Inspect `exe_path` for a trailing `QLPKG001` bundle and extract all files into `dest_dir`.
/// Returns `Ok(true)` if an embedded bundle was extracted, `Ok(false)` if none is present.
pub fn extract_self_extracting(exe_path: &Path, dest_dir: &Path) -> io::Result<bool> {
    let bytes = fs::read(exe_path)?;
    if bytes.len() < SFX_FOOTER_LEN || &bytes[bytes.len() - 8..] != SFX_MAGIC {
        return Ok(false);
    }
    let footer_start = bytes.len() - SFX_FOOTER_LEN;
    let offset = u64::from_le_bytes(
        bytes[footer_start..footer_start + 8]
            .try_into()
            .map_err(|_| io::Error::other("Corrupt SFX footer"))?,
    ) as usize;
    if offset > footer_start {
        return Err(io::Error::other("Corrupt SFX archive offset"));
    }
    let mut cursor = &bytes[offset..footer_start];
    fn take<'a>(cur: &mut &'a [u8], n: usize) -> io::Result<&'a [u8]> {
        if cur.len() < n {
            return Err(io::Error::other("Truncated SFX archive"));
        }
        let (head, tail) = cur.split_at(n);
        *cur = tail;
        Ok(head)
    }
    let count = u32::from_le_bytes(take(&mut cursor, 4)?.try_into().unwrap()) as usize;
    fs::create_dir_all(dest_dir)?;
    for _ in 0..count {
        let name_len = u32::from_le_bytes(take(&mut cursor, 4)?.try_into().unwrap()) as usize;
        let name = std::str::from_utf8(take(&mut cursor, name_len)?)
            .map_err(|_| io::Error::other("Non-UTF-8 SFX entry path"))?;
        let rel = validate_bundle_relpath(name).map_err(io::Error::other)?;
        let data_len = u64::from_le_bytes(take(&mut cursor, 8)?.try_into().unwrap()) as usize;
        let data = take(&mut cursor, data_len)?;
        let target = dest_dir.join(rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&target, data)?;
    }
    if !cursor.is_empty() {
        return Err(io::Error::other("Trailing bytes in SFX archive"));
    }
    Ok(true)
}

/// Write a UTF-16LE `setup-error.txt` message alongside the package root.
pub fn write_utf16_error_log(package_root: &Path, message: &str) {
    let path = package_root.join("setup-error.txt");
    let mut bytes = Vec::with_capacity(2 + message.len() * 2);
    bytes.extend_from_slice(&[0xFF, 0xFE]); // UTF-16LE BOM
    for unit in message.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let _ = fs::write(path, bytes);
}

/// Compute the active payload and signed file lists for `package_root`.
pub fn collect_payload_lists(package_root: &Path) -> (Vec<&'static str>, Vec<&'static str>) {
    let mut payload: Vec<&'static str> = PAYLOAD_FILES.to_vec();
    let mut signed: Vec<&'static str> = SIGNED_FILES.to_vec();
    if package_root.join(WOW_PAYLOAD_FILES[0]).is_file() {
        payload.extend_from_slice(WOW_PAYLOAD_FILES);
        for &file in WOW_PAYLOAD_FILES {
            if file.ends_with(".dll") {
                signed.push(file);
            }
        }
    }
    if package_root.join(SINGLE_DISPLAY_FILE).is_file() {
        payload.push(SINGLE_DISPLAY_FILE);
        signed.push(SINGLE_DISPLAY_FILE);
    }
    (payload, signed)
}

/// Verify that every required file in `payload` exists in `package_root`.
pub fn verify_payload_present(package_root: &Path, payload: &[&str]) -> Result<(), String> {
    for &name in payload {
        if !package_root.join(name).is_file() {
            return Err(format!("Missing package file: {name}"));
        }
    }
    Ok(())
}

/// Parse `bcdedit /enum {current}` output across English, Portuguese, Spanish, French, German, and Italian locales.
pub fn parse_bcdedit_testsigning(output: &str) -> bool {
    for line in output.lines() {
        let lower = line.to_ascii_lowercase();
        let mut parts = lower.split_whitespace();
        if parts.next() == Some("testsigning") {
            if let Some(val) = parts.next() {
                if matches!(val, "yes" | "sim" | "si" | "sí" | "sì" | "oui" | "ja" | "true" | "1")
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Copy optional Direct3D application files (`direct3d/d3d11.dll`, `direct3d/dxgi.dll`) into `app_dir`.
pub fn copy_application_files(package_root: &Path, app_dir: &Path) -> io::Result<usize> {
    fs::create_dir_all(app_dir)?;
    let mut copied = 0usize;
    for &rel in APPLICATION_FILES {
        let src = package_root.join(rel);
        if src.is_file() {
            if let Some(name) = src.file_name() {
                fs::copy(&src, app_dir.join(name))?;
                copied += 1;
            }
        }
    }
    Ok(copied)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AdapterStatus {
    pub instance: String,
    pub status: String,
    pub problem: u32,
    pub driver_version: String,
    pub service: String,
    pub driver_inf: String,
}

pub fn format_check_json(
    package_root: &Path,
    test_signing: bool,
    catalog_valid: bool,
    adapters: &[AdapterStatus],
) -> String {
    let mut out = String::new();
    out.push_str("{\n");
    out.push_str(&format!(
        "  \"PackageRoot\": {},\n",
        json_escape(&package_root.display().to_string())
    ));
    out.push_str(&format!("  \"TestSigning\": {test_signing},\n"));
    out.push_str(&format!("  \"CatalogSignatureValid\": {catalog_valid},\n"));
    out.push_str("  \"Adapters\": [");
    for (idx, a) in adapters.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "\n    {{\"Status\": {}, \"Instance\": {}, \"Problem\": {}, \"DriverVersion\": {}, \"Service\": {}, \"DriverInf\": {}}}",
            json_escape(&a.status),
            json_escape(&a.instance),
            a.problem,
            json_escape(&a.driver_version),
            json_escape(&a.service),
            json_escape(&a.driver_inf),
        ));
    }
    if !adapters.is_empty() {
        out.push_str("\n  ");
    }
    out.push_str("]\n}\n");
    out
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Run the installer workflow. On non-Windows hosts this reports the guest-only requirement cleanly.
pub fn run(opts: &Options) -> Result<i32, String> {
    #[cfg(not(windows))]
    {
        let _ = opts;
        Err("This installer runs inside the Windows guest.".to_owned())
    }
    #[cfg(windows)]
    {
        windows_impl::run(opts)
    }
}

#[cfg(windows)]
mod windows_impl {
    use super::*;
    use std::{ffi::c_void, process::Command, ptr};

    const SYSTEM_CODEINTEGRITY_INFORMATION_CLASS: i32 = 103;
    const CODEINTEGRITY_OPTION_TESTSIGN: u32 = 0x0000_0002;
    const CRYPTCAT_OPEN_EXISTING: u32 = 0x0000_0004;
    const CRYPTCAT_VERSION_2: u32 = 0x0000_0200;
    const CRYPTCAT_ATTR_FLAGS: u32 = 0x1000_0000 | 0x0000_0001 | 0x0001_0000;
    const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as isize;
    const KEY_READ_WRITE: u32 = 0x0002_0019 | 0x0002_0006;
    const REG_SZ: u32 = 1;
    const REG_DWORD: u32 = 4;

    #[repr(C)]
    struct SystemCodeIntegrityInfo {
        length: u32,
        options: u32,
    }

    #[link(name = "ntdll")]
    extern "system" {
        fn NtQuerySystemInformation(
            class: i32,
            info: *mut SystemCodeIntegrityInfo,
            info_len: u32,
            ret_len: *mut u32,
        ) -> i32;
    }

    #[link(name = "wintrust")]
    extern "system" {
        fn CryptCATOpen(
            file: *const u16,
            flags: u32,
            prov: usize,
            version: u32,
            encoding: u32,
        ) -> isize;
        fn CryptCATPutCatAttrInfo(
            cat: isize,
            tag: *const u16,
            flags: u32,
            bytes: u32,
            data: *const u8,
        ) -> *mut c_void;
        fn CryptCATPersistStore(cat: isize) -> i32;
        fn CryptCATClose(cat: isize) -> i32;
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            key: isize,
            subkey: *const u16,
            options: u32,
            access: u32,
            out: *mut isize,
        ) -> i32;
        fn RegQueryValueExW(
            key: isize,
            name: *const u16,
            reserved: *mut u32,
            kind: *mut u32,
            data: *mut u8,
            size: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            key: isize,
            name: *const u16,
            reserved: u32,
            kind: u32,
            data: *const u8,
            size: u32,
        ) -> i32;
        fn RegDeleteValueW(key: isize, name: *const u16) -> i32;
        fn RegCloseKey(key: isize) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn system_tool(name: &str) -> PathBuf {
        let root = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let candidate = root.join("System32").join(name);
        if candidate.is_file() {
            candidate
        } else {
            PathBuf::from(name)
        }
    }

    fn is_test_signing_enabled() -> bool {
        let mut info = SystemCodeIntegrityInfo {
            length: 8,
            options: 0,
        };
        let mut ret = 0u32;
        // SAFETY: `info` is initialized with `length == 8` matching `SYSTEM_CODEINTEGRITY_INFORMATION`.
        let status = unsafe {
            NtQuerySystemInformation(SYSTEM_CODEINTEGRITY_INFORMATION_CLASS, &mut info, 8, &mut ret)
        };
        if status == 0 && (info.options & CODEINTEGRITY_OPTION_TESTSIGN) != 0 {
            return true;
        }
        Command::new(system_tool("bcdedit.exe"))
            .args(["/enum", "{current}"])
            .output()
            .ok()
            .is_some_and(|out| parse_bcdedit_testsigning(&String::from_utf8_lossy(&out.stdout)))
    }

    fn restore_firmware_fallback() -> bool {
        let subkey = wide(r"SYSTEM\CurrentControlSet\Enum\ROOT\BASICDISPLAY\0000");
        let value_name = wide("ConfigFlags");
        let mut hkey = 0isize;
        // SAFETY: valid NUL-terminated UTF-16 strings and output key handle.
        if unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                subkey.as_ptr(),
                0,
                KEY_READ_WRITE,
                &mut hkey,
            )
        } != 0
        {
            return false;
        }
        let mut kind = 0u32;
        let mut flags = 0u32;
        let mut size = 4u32;
        let mut reboot = false;
        // SAFETY: `flags` is 4 bytes matching `size == 4`.
        if unsafe {
            RegQueryValueExW(
                hkey,
                value_name.as_ptr(),
                ptr::null_mut(),
                &mut kind,
                (&mut flags as *mut u32).cast(),
                &mut size,
            )
        } == 0
            && kind == REG_DWORD
            && (flags & 1) != 0
        {
            println!("==> Restoring the firmware display fallback for driver updates");
            flags &= !1u32;
            let _ = unsafe {
                RegSetValueExW(
                    hkey,
                    value_name.as_ptr(),
                    0,
                    REG_DWORD,
                    (&flags as *const u32).cast(),
                    4,
                )
            };
            reboot = true;
        }
        unsafe { RegCloseKey(hkey) };
        reboot
    }

    pub fn add_catalog_attributes(
        catalog_path: &Path,
        os_targets: &str,
        hardware_id: &str,
    ) -> Result<(), String> {
        let wpath = wide(&catalog_path.to_string_lossy());
        // SAFETY: valid UTF-16 path and documented WinTrust flags.
        let hcat = unsafe {
            CryptCATOpen(
                wpath.as_ptr(),
                CRYPTCAT_OPEN_EXISTING,
                0,
                CRYPTCAT_VERSION_2,
                0,
            )
        };
        if hcat == 0 || hcat == -1 {
            return Err("CryptCATOpen failed".to_owned());
        }
        let hwid_lower = hardware_id.to_ascii_lowercase();
        let pairs = [
            ("OS", os_targets),
            ("HWID1", hwid_lower.as_str()),
            ("OSAttr", "2:10.0"),
        ];
        let mut result = Ok(());
        for (tag, val) in pairs {
            let wtag = wide(tag);
            let wval: Vec<u8> = wide(val).into_iter().flat_map(u16::to_le_bytes).collect();
            // SAFETY: valid open catalog handle and UTF-16LE buffer.
            let ptr = unsafe {
                CryptCATPutCatAttrInfo(
                    hcat,
                    wtag.as_ptr(),
                    CRYPTCAT_ATTR_FLAGS,
                    wval.len() as u32,
                    wval.as_ptr(),
                )
            };
            if ptr.is_null() {
                result = Err(format!("CryptCATPutCatAttrInfo failed for {tag}"));
                break;
            }
        }
        if result.is_ok() && unsafe { CryptCATPersistStore(hcat) } == 0 {
            result = Err("CryptCATPersistStore failed".to_owned());
        }
        unsafe { CryptCATClose(hcat) };
        result
    }

    fn find_wdk_tool(package_root: &Path, wdk_tools: Option<&Path>, name: &str) -> Option<PathBuf> {
        for candidate in [package_root.join("tools").join(name), package_root.join(name)] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        if let Some(dir) = wdk_tools {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }

    fn install_single_display_handoff(package_root: &Path) -> Result<(), String> {
        let src = package_root.join(SINGLE_DISPLAY_FILE);
        if !src.is_file() {
            return Ok(());
        }
        let program_files = std::env::var_os("ProgramFiles")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
        let dir = program_files.join("Qemu Lightning Graphics");
        fs::create_dir_all(&dir).map_err(|e| format!("Failed creating {}: {e}", dir.display()))?;
        let dst = dir.join(SINGLE_DISPLAY_FILE);
        let stale = dir.join("QemuLightningSingleDisplay.old");
        let _ = fs::remove_file(&stale);
        if dst.is_file() && fs::copy(&src, &dst).is_err() {
            let _ = fs::rename(&dst, &stale);
        }
        fs::copy(&src, &dst).map_err(|e| format!("Failed copying {}: {e}", dst.display()))?;
        let run_cmd = format!("\"{}\" --apply", dst.display());
        let subkey = wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run");
        let val_name = wide("QemuLightningSingleDisplay");
        let val_bytes: Vec<u8> = wide(&run_cmd).into_iter().flat_map(u16::to_le_bytes).collect();
        let mut hkey = 0isize;
        // SAFETY: valid NUL-terminated UTF-16 strings and output key handle.
        let open_rc = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                subkey.as_ptr(),
                0,
                KEY_READ_WRITE,
                &mut hkey,
            )
        };
        if open_rc != 0 {
            return Err(format!("RegOpenKeyExW(HKLM\\...\\Run) failed with {open_rc}"));
        }
        // SAFETY: valid open registry key handle and UTF-16LE REG_SZ buffer.
        let set_rc = unsafe {
            RegSetValueExW(
                hkey,
                val_name.as_ptr(),
                0,
                REG_SZ,
                val_bytes.as_ptr(),
                val_bytes.len() as u32,
            )
        };
        unsafe { RegCloseKey(hkey) };
        if set_rc != 0 {
            return Err(format!("RegSetValueExW(QemuLightningSingleDisplay) failed with {set_rc}"));
        }
        Ok(())
    }

    fn windows_powershell() -> PathBuf {
        let root = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let candidate = root
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        if candidate.is_file() {
            candidate
        } else {
            PathBuf::from("powershell.exe")
        }
    }

    fn sign_package_with_windows_pki(
        package_root: &Path,
        payload: &[&str],
        signed_files: &[&str],
    ) -> Result<(), String> {
        let ps = windows_powershell();
        let pid = std::process::id();
        let staging = std::env::temp_dir().join(format!("QemuLightningCatalog-{pid}"));
        let temp_cat = std::env::temp_dir().join(format!("QemuLightningGraphics-{pid}.cat"));
        let _ = fs::remove_dir_all(&staging);
        let _ = fs::remove_file(&temp_cat);

        // 1. Ensure/trust machine development certificate and sign PE binaries BEFORE hashing into .cat.
        let sign_script = "\
$ErrorActionPreference = 'Stop'; \
$subj = $env:QLG_CERT_SUBJECT; \
$cert = Get-ChildItem Cert:\\LocalMachine\\My -ErrorAction SilentlyContinue | \
    Where-Object { $_.Subject -eq $subj -and $_.NotAfter -gt (Get-Date).AddDays(1) } | \
    Sort-Object NotAfter -Descending | Select-Object -First 1; \
if (-not $cert) { \
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $subj \
        -CertStoreLocation 'Cert:\\LocalMachine\\My' -KeyAlgorithm RSA -KeyLength 2048 \
        -HashAlgorithm SHA256 -KeyExportPolicy NonExportable \
        -NotBefore (Get-Date).AddDays(-1) -NotAfter (Get-Date).AddDays(365); \
} \
$cer = Join-Path $env:TEMP ('qlg-cert-' + $PID + '.cer'); \
try { \
    Export-Certificate -Cert $cert -FilePath $cer | Out-Null; \
    foreach ($st in @('Root', 'TrustedPublisher')) { \
        $sp = 'Cert:\\LocalMachine\\' + $st; \
        if (-not (Get-ChildItem $sp -ErrorAction SilentlyContinue | Where-Object { $_.Thumbprint -eq $cert.Thumbprint })) { \
            Import-Certificate -FilePath $cer -CertStoreLocation $sp | Out-Null; \
        } \
    } \
} finally { \
    Remove-Item -LiteralPath $cer -Force -ErrorAction SilentlyContinue; \
} \
foreach ($rel in ($env:QLG_SIGNED_LIST -split ';')) { \
    if ($rel) { \
        $fp = Join-Path $env:QLG_PKG_ROOT $rel; \
        $sig = Set-AuthenticodeSignature -FilePath $fp -Certificate $cert -HashAlgorithm SHA256; \
        if ($sig.Status -ne 'Valid') { throw ('Authenticode failed for ' + $rel + ': ' + $sig.Status); } \
    } \
}";
        let out = Command::new(&ps)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                sign_script,
            ])
            .env("QLG_CERT_SUBJECT", CERTIFICATE_SUBJECT)
            .env("QLG_PKG_ROOT", package_root)
            .env("QLG_SIGNED_LIST", signed_files.join(";"))
            .output()
            .map_err(|e| format!("Failed invoking PowerShell PKI signing: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "PowerShell binary signing failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }

        // 2. Stage signed payload and build Version 2.0 catalog, then stamp HWID/OS via native WinTrust.
        fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
        for &name in payload {
            if let Err(e) = fs::copy(package_root.join(name), staging.join(name)) {
                let _ = fs::remove_dir_all(&staging);
                return Err(format!("Failed staging {name} for catalog: {e}"));
            }
        }
        let cat_out = Command::new(&ps)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                "$ErrorActionPreference='Stop'; New-FileCatalog -Path $env:QLG_STAGING -CatalogFilePath $env:QLG_TEMP_CAT -CatalogVersion 2.0 | Out-Null",
            ])
            .env("QLG_STAGING", &staging)
            .env("QLG_TEMP_CAT", &temp_cat)
            .output()
            .map_err(|e| format!("Failed invoking New-FileCatalog: {e}"))?;
        let _ = fs::remove_dir_all(&staging);
        if !cat_out.status.success() {
            let _ = fs::remove_file(&temp_cat);
            return Err(format!(
                "New-FileCatalog failed: {}",
                String::from_utf8_lossy(&cat_out.stderr).trim()
            ));
        }
        if let Err(e) = add_catalog_attributes(&temp_cat, INF2CAT_TARGETS, HARDWARE_ID) {
            let _ = fs::remove_file(&temp_cat);
            return Err(e);
        }

        // 3. Sign the stamped catalog and place it beside QemuLightningGraphics.inf.
        let sign_cat = "\
$ErrorActionPreference = 'Stop'; \
$cert = Get-ChildItem Cert:\\LocalMachine\\My | \
    Where-Object { $_.Subject -eq $env:QLG_CERT_SUBJECT } | \
    Sort-Object NotAfter -Descending | Select-Object -First 1; \
$sig = Set-AuthenticodeSignature -FilePath $env:QLG_TEMP_CAT -Certificate $cert -HashAlgorithm SHA256; \
if ($sig.Status -ne 'Valid') { throw ('Catalog signing failed: ' + $sig.Status); }";
        let sign_cat_out = Command::new(&ps)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                sign_cat,
            ])
            .env("QLG_CERT_SUBJECT", CERTIFICATE_SUBJECT)
            .env("QLG_TEMP_CAT", &temp_cat)
            .output()
            .map_err(|e| format!("Failed signing catalog: {e}"))?;
        if !sign_cat_out.status.success() {
            let _ = fs::remove_file(&temp_cat);
            return Err(format!(
                "Catalog Authenticode signing failed: {}",
                String::from_utf8_lossy(&sign_cat_out.stderr).trim()
            ));
        }
        fs::copy(&temp_cat, package_root.join("QemuLightningGraphics.cat"))
            .map_err(|e| format!("Failed writing QemuLightningGraphics.cat: {e}"))?;
        let _ = fs::remove_file(&temp_cat);
        Ok(())
    }

    pub fn run(opts: &Options) -> Result<i32, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut extracted_temp: Option<PathBuf> = None;
        let package_root = match &opts.package_root {
            Some(dir) => dir.clone(),
            None => {
                let temp_dir = std::env::temp_dir()
                    .join(format!("QemuLightningSetup-{}", std::process::id()));
                let _ = fs::remove_dir_all(&temp_dir);
                if extract_self_extracting(&exe, &temp_dir).map_err(|e| e.to_string())? {
                    extracted_temp = Some(temp_dir.clone());
                    temp_dir
                } else {
                    exe.parent()
                        .map(Path::to_path_buf)
                        .ok_or_else(|| "Cannot determine package root".to_owned())?
                }
            }
        };
        let log_dir = std::env::var_os("ProgramFiles")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"))
            .join("Qemu Lightning");
        let _ = fs::create_dir_all(&log_dir);
        let _ = fs::remove_file(log_dir.join("setup-error.txt"));
        let res = run_in_root(&package_root, opts);
        if let Err(ref msg) = res {
            write_utf16_error_log(&log_dir, msg);
        }
        if let Some(dir) = extracted_temp {
            let _ = fs::remove_dir_all(dir);
        }
        res
    }

    fn run_in_root(package_root: &Path, opts: &Options) -> Result<i32, String> {
        let test_signing = is_test_signing_enabled();
        let catalog_exists = package_root.join("QemuLightningGraphics.cat").is_file();
        if opts.check_only {
            print!(
                "{}",
                format_check_json(package_root, test_signing, catalog_exists, &[])
            );
            return Ok(0);
        }
        if opts.uninstall {
            restore_firmware_fallback();
            println!("==> Removing the driver package");
            let pnputil = system_tool("pnputil.exe");
            let _ = Command::new(&pnputil)
                .args(["/enable-device", r"ROOT\BASICDISPLAY\0000"])
                .status();
            let _ = Command::new(system_tool("schtasks.exe"))
                .args(["/Delete", "/TN", "QemuLightning.SingleDisplay", "/F"])
                .status();
            let run_subkey = wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run");
            let run_val = wide("QemuLightningSingleDisplay");
            let mut hkey = 0isize;
            if unsafe {
                RegOpenKeyExW(HKEY_LOCAL_MACHINE, run_subkey.as_ptr(), 0, KEY_READ_WRITE, &mut hkey)
            } == 0
            {
                unsafe {
                    RegDeleteValueW(hkey, run_val.as_ptr());
                    RegCloseKey(hkey);
                }
            }
            let out = Command::new(&pnputil)
                .args(["/enum-drivers"])
                .output()
                .map_err(|e| format!("pnputil /enum-drivers failed: {e}"))?;
            let text = String::from_utf8_lossy(&out.stdout);
            let mut current_oem: Option<String> = None;
            for line in text.lines() {
                let trimmed = line.trim();
                if let Some((_, val)) = trimmed.split_once(':') {
                    let val = val.trim();
                    if val.to_ascii_lowercase().starts_with("oem")
                        && val.to_ascii_lowercase().ends_with(".inf")
                    {
                        current_oem = Some(val.to_owned());
                    } else if val.eq_ignore_ascii_case("QemuLightningGraphics.inf") {
                        if let Some(oem) = current_oem.take() {
                            let status = Command::new(&pnputil)
                                .args(["/delete-driver", &oem, "/uninstall"])
                                .status()
                                .map_err(|e| format!("pnputil delete failed: {e}"))?;
                            let code = status.code().unwrap_or(1);
                            if code != 0 && code != REBOOT_EXIT_CODE {
                                return Err(format!(
                                    "Could not remove {oem}: pnputil exit {code}"
                                ));
                            }
                        }
                    }
                }
            }
            println!("Done. A reboot completes the removal.");
            return Ok(0);
        }

        let (payload, signed_files) = collect_payload_lists(package_root);
        verify_payload_present(package_root, &payload)?;
        let inf_path = package_root.join("QemuLightningGraphics.inf");
        let inf_text =
            fs::read_to_string(&inf_path).map_err(|e| format!("Cannot read INF: {e}"))?;
        let _expected_version = parse_inf_driver_version(&inf_text)
            .ok_or_else(|| "The package INF has no DriverVer.".to_owned())?;

        let mut reboot_required = restore_firmware_fallback();
        if !test_signing {
            if !opts.enable_test_signing {
                return Err(
                    "Windows test signing is off. Re-run with --enable-test-signing (Secure Boot off), reboot, and run again."
                        .to_owned(),
                );
            }
            println!("==> Enabling test signing; reboot, then run setup again");
            let status = Command::new(system_tool("bcdedit.exe"))
                .args(["/set", "testsigning", "on"])
                .status()
                .map_err(|e| format!("bcdedit failed: {e}"))?;
            if !status.success() {
                return Err(
                    "Test signing is off and bcdedit failed. Disable Secure Boot in VM settings, reboot, and run Setup again."
                        .to_owned(),
                );
            }
            return Ok(REBOOT_EXIT_CODE);
        }

        if let (Some(signtool), Some(inf2cat)) = (
            find_wdk_tool(package_root, opts.wdk_tools.as_deref(), "signtool.exe"),
            find_wdk_tool(package_root, opts.wdk_tools.as_deref(), "Inf2Cat.exe"),
        ) {
            println!("==> Signing payload and generating catalog with WDK tools");
            for &name in &signed_files {
                let s = Command::new(&signtool)
                    .args(["sign", "/fd", "SHA256", "/sm", "/s", "My", "/n", CERTIFICATE_SUBJECT])
                    .arg(package_root.join(name))
                    .status()
                    .map_err(|e| format!("signtool failed: {e}"))?;
                if !s.success() {
                    return Err(format!("signtool failed for {name}"));
                }
            }
            let staging = std::env::temp_dir().join(format!(
                "QemuLightningCatalog-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&staging);
            fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
            for &name in &payload {
                let _ = fs::copy(package_root.join(name), staging.join(name));
            }
            let status = Command::new(&inf2cat)
                .arg(format!("/driver:{}", staging.display()))
                .arg(format!("/os:{INF2CAT_TARGETS}"))
                .status()
                .map_err(|e| format!("Inf2Cat failed: {e}"))?;
            if !status.success() {
                let _ = fs::remove_dir_all(&staging);
                return Err("Inf2Cat failed".to_owned());
            }
            let cat = staging.join("QemuLightningGraphics.cat");
            let _ = add_catalog_attributes(&cat, INF2CAT_TARGETS, HARDWARE_ID);
            let s = Command::new(&signtool)
                .args(["sign", "/fd", "SHA256", "/sm", "/s", "My", "/n", CERTIFICATE_SUBJECT])
                .arg(&cat)
                .status()
                .map_err(|e| format!("signtool failed for catalog: {e}"))?;
            if !s.success() {
                let _ = fs::remove_dir_all(&staging);
                return Err("signtool failed for catalog".to_owned());
            }
            fs::copy(&cat, package_root.join("QemuLightningGraphics.cat"))
                .map_err(|e| e.to_string())?;
            let _ = fs::remove_dir_all(&staging);
        } else if !package_root.join("QemuLightningGraphics.cat").is_file() {
            println!("==> Signing payload and generating catalog with Windows PKI");
            sign_package_with_windows_pki(package_root, &payload, &signed_files)?;
        }

        println!("==> Installing through Windows PnP");
        let pnputil = system_tool("pnputil.exe");
        let output = Command::new(&pnputil)
            .args(["/add-driver"])
            .arg(&inf_path)
            .arg("/install")
            .output()
            .map_err(|e| format!("Failed to invoke {}: {e}", pnputil.display()))?;
        print!("{}", String::from_utf8_lossy(&output.stdout));
        let code = output.status.code().unwrap_or(1);
        if code != 0 && code != REBOOT_EXIT_CODE && code != NO_CHANGE_EXIT_CODE {
            return Err(format!("pnputil failed with exit code {code}"));
        }
        reboot_required |= code == REBOOT_EXIT_CODE;

        if let Some(app_dir) = &opts.application_dir {
            println!("==> Copying Direct3D bridge DLLs beside {}", app_dir.display());
            copy_application_files(package_root, app_dir).map_err(|e| e.to_string())?;
        }
        install_single_display_handoff(package_root)?;
        Ok(if reboot_required { REBOOT_EXIT_CODE } else { 0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_options_parse_both_posix_and_legacy_powershell_flags() {
        let opts = Options::parse([
            "-PackageRoot",
            "/tmp/pkg",
            "-EnableTestSigning",
            "--application-dir",
            "/tmp/app",
        ])
        .unwrap();
        assert_eq!(opts.package_root, Some(PathBuf::from("/tmp/pkg")));
        assert_eq!(opts.application_dir, Some(PathBuf::from("/tmp/app")));
        assert!(opts.enable_test_signing);
        assert!(!opts.check_only);
        assert!(!opts.uninstall);
        assert!(Options::parse(["--bogus"]).is_err());
    }

    #[test]
    fn parses_real_inf_driver_version() {
        let inf = include_str!("../QemuLightningGraphics.inf");
        let version = parse_inf_driver_version(inf).expect("DriverVer present");
        assert!(version.starts_with("0.4."));
        assert_eq!(
            parse_inf_driver_version("DriverVer = 10/09/2026, 0.1.0.928 ; comment"),
            Some("0.1.0.928".to_owned())
        );
        assert_eq!(parse_inf_driver_version("[Version]\nClass=Display"), None);
    }

    #[test]
    fn self_extracting_bundle_round_trips_and_rejects_path_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let stub = dir.path().join("stub.exe");
        let f1 = dir.path().join("a.sys");
        let f2 = dir.path().join("b.dll");
        fs::write(&stub, b"MZ-FAKE-PE-HEADER").unwrap();
        fs::write(&f1, b"kernel-driver-bytes").unwrap();
        fs::write(&f2, b"direct3d-bridge-bytes").unwrap();

        let sfx = dir.path().join("setup.exe");
        pack_self_extracting(
            &stub,
            &[(&f1, "QemuLightningGraphics.sys"), (&f2, "direct3d/d3d11.dll")],
            &sfx,
        )
        .unwrap();

        let extracted = dir.path().join("out");
        assert!(extract_self_extracting(&sfx, &extracted).unwrap());
        assert_eq!(
            fs::read(extracted.join("QemuLightningGraphics.sys")).unwrap(),
            b"kernel-driver-bytes"
        );
        assert_eq!(
            fs::read(extracted.join("direct3d/d3d11.dll")).unwrap(),
            b"direct3d-bridge-bytes"
        );
        // Plain stub without footer returns Ok(false).
        assert!(!extract_self_extracting(&stub, &extracted).unwrap());
        // Path traversal is rejected.
        assert!(validate_bundle_relpath("../evil.dll").is_err());
        assert!(validate_bundle_relpath("C:\\evil.dll").is_err());
    }

    #[test]
    fn bcdedit_testsigning_parser_handles_localized_windows_outputs() {
        assert!(parse_bcdedit_testsigning("testsigning             Yes\n"));
        assert!(parse_bcdedit_testsigning("testsigning             Sim\n"));
        assert!(parse_bcdedit_testsigning("testsigning             Sí\n"));
        assert!(parse_bcdedit_testsigning("testsigning             Oui\n"));
        assert!(!parse_bcdedit_testsigning("testsigning             No\n"));
        assert!(!parse_bcdedit_testsigning("testsigning             Não\n"));
    }

    #[test]
    fn payload_verification_and_utf16_error_log_work() {
        let dir = tempfile::tempdir().unwrap();
        for &name in PAYLOAD_FILES {
            fs::write(dir.path().join(name), b"x").unwrap();
        }
        let (payload, signed) = collect_payload_lists(dir.path());
        assert_eq!(payload.len(), PAYLOAD_FILES.len());
        assert_eq!(signed.len(), SIGNED_FILES.len());
        assert!(verify_payload_present(dir.path(), &payload).is_ok());

        write_utf16_error_log(dir.path(), "ok");
        let raw = fs::read(dir.path().join("setup-error.txt")).unwrap();
        assert_eq!(raw, vec![0xFF, 0xFE, b'o', 0, b'k', 0]);
    }
}
