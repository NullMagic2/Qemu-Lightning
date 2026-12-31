//! Module: lightning.transfers.setup
//! Purpose: Unified Windows Guest Tools and Qemu-Lightning Graphics Driver installer.
//! Created: 2026-10-08
//! Architecture: Installs versioned user-mode Guest Tools under LocalAppData and activates
//! the build-time signed WDDM graphics driver from `driver/` on the setup media via self-elevation
//! (`QemuGuestSetup.exe --activate-driver` with `SW_SHOWNORMAL`, zero decoupled setup binaries,
//! zero `%TEMP%` extraction, and zero PowerShell subprocesses).
use super::win32::{process, registry::RegistryKey, shell};
#[cfg(not(test))]
use super::win32::{window, Hwnd};
#[cfg(not(test))]
use std::process::Command;
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const VERSION: &str = super::wire::GUEST_TOOLS_VERSION;
use super::packages::{self, owned_directory, FILES, MARKER};

const DRIVER_DIR_NAME: &str = "driver";
const DRIVER_INF_NAME: &str = "QemuLightningGraphics.inf";
const DRIVER_CAT_NAME: &str = "QemuLightningGraphics.cat";
const DRIVER_CER_NAME: &str = "QemuLightningGraphics.cer";
const REQUIRED_DRIVER_FILES: &[&str] = &[
    DRIVER_INF_NAME,
    DRIVER_CAT_NAME,
    DRIVER_CER_NAME,
    "QemuLightningGraphics.sys",
    "QemuLightningVulkan.dll",
    "QemuLightningVulkan.json",
    "QemuLightningD3D10.dll",
    "QemuLightningD3D12Bootstrap.dll",
    "QemuLightningShader.dll",
    "vulkan-1.dll",
];

#[cfg(not(test))]
const DISPLAY_CLASS_KEY: &str =
    "SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}";
#[cfg(not(test))]
const LIGHTNING_PCI_ID: &str = "ven_1234&dev_11f1";
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
#[cfg(not(test))]
const RUN_NAME: &str = "QemuGuestTools";
#[cfg(test)]
const RUN_NAME: &str = "QemuGuestToolsValidation";
#[cfg(test)]
const UNINSTALL_KEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\QemuGuestToolsValidation";
#[cfg(not(test))]
const UNINSTALL_KEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\QemuGuestTools";
const UNINSTALL_VALUES: [&str; 4] = [
    "DisplayName",
    "DisplayVersion",
    "InstallLocation",
    "UninstallString",
];

pub const EXIT_OK: i32 = 0;
pub const EXIT_NO_CHANGE: i32 = 259;
pub const EXIT_REBOOT_DRIVER: i32 = 3010;
pub const EXIT_REBOOT_TESTSIGN: i32 = 3011;
pub const EXIT_SECUREBOOT_BLOCKED: i32 = 3012;
pub const EXIT_MISSING_DRIVER_FILES: i32 = 2;
pub const EXIT_CERT_TRUST_FAILED: i32 = 3;
pub const EXIT_PNPUTIL_BASE: i32 = 10_000;

fn root() -> io::Result<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|base| PathBuf::from(base).join("Qemu").join("GuestTools"))
        .ok_or_else(|| io::Error::other("LocalAppData is unavailable"))
}

fn plain_directory(path: &Path) -> io::Result<()> {
    packages::plain(path, true)
}

fn config_valid(config: &str) -> io::Result<()> {
    let mut lines = config.lines();
    let address = lines.next().unwrap_or("");
    let token = lines.next().unwrap_or("");

    if address.parse::<std::net::SocketAddr>().is_err()
        || !super::wire::valid_token_id(token)
        || lines.next().is_some()
    {
        return Err(io::Error::other(
            "Guest-tools media has an invalid configuration",
        ));
    }
    Ok(())
}

/// Parse `DriverVer = MM/DD/YYYY, X.Y.Z.W` from `QemuLightningGraphics.inf`.
pub fn parse_inf_driver_version(inf_text: &str) -> Option<String> {
    for line in inf_text.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("DriverVer") else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let (_, ver_part) = rest.split_once(',')?;
        let ver = ver_part.split(';').next().unwrap_or("").trim();
        if !ver.is_empty() {
            return Some(ver.to_owned());
        }
    }
    None
}

/// Parse `bcdedit /enum {current}` across English, Portuguese, Spanish, French, German, and Italian locales.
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

/// Stop the background helper through its Win32 event target.
/// Use the current user's owned installation path to identify the process.
#[cfg(not(test))]
fn close_running_helper(root: &Path, removing: bool) -> io::Result<bool> {
    const CLOSE_TIMEOUT_MS: u32 = 15_000;
    let retry = || {
        io::Error::other("Guest tools or setup is already starting. Wait a moment and try again.")
    };
    let hwnd = window::find_window("QemuTransferWindow").ok_or_else(retry)?;
    let pid = window::window_thread_process_id(hwnd).ok_or_else(retry)?;
    let proc_handle = process::open_process(
        process::PROCESS_SYNCHRONIZE | process::PROCESS_QUERY_LIMITED_INFORMATION,
        pid,
    )?;
    let executable = process::query_full_image_name(&proc_handle)?;
    let version = executable.parent().ok_or_else(retry)?;
    if executable.file_name().and_then(|name| name.to_str()) != Some(FILES[0])
        || version.parent() != Some(root)
        || owned_directory(version).is_err()
    {
        return Err(io::Error::other(
            "End the manually started Guest Tools process in Task Manager, then run setup again.",
        ));
    }
    if !super::confirm_update(removing) {
        return Ok(false);
    }

    if window::window_thread_process_id(hwnd) == Some(pid) {
        let _ = window::post_message(hwnd, window::WM_CLOSE, 0, 0);
    }
    match process::wait_handle(&proc_handle, CLOSE_TIMEOUT_MS)? {
        process::WaitStatus::Signaled => Ok(true),
        process::WaitStatus::Abandoned | process::WaitStatus::TimedOut => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "Guest tools are still busy. Let them finish and run setup again.",
        )),
    }
}

/// Stage a complete immutable version before changing either registration key.
fn install() -> io::Result<Option<String>> {
    let source = std::env::current_exe()?.parent().unwrap().to_owned();
    install_from(&source)
}

fn registered_version(root: &Path, startup: &RegistryKey) -> Option<PathBuf> {
    let value = startup.read_string(RUN_NAME)?;
    let exe = PathBuf::from(value.strip_prefix('"')?.split_once('"')?.0);
    let dir = exe.parent()?;
    if dir.parent()? != root || exe.file_name()? != FILES[0] {
        return None;
    }
    owned_directory(dir).ok()?;
    for file in FILES {
        packages::plain(&dir.join(file), false).ok()?;
    }
    Some(dir.to_owned())
}

#[cfg(not(test))]
fn start_helper(version: &Path) -> io::Result<()> {
    let mut child = Command::new(version.join(FILES[0]))
        .arg("--background")
        .spawn()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while std::time::Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            return Err(io::Error::other(format!(
                "Guest Tools exited early ({status})"
            )));
        }
        if let Some(hwnd) = window::find_window("QemuTransferWindow") {
            if window::window_thread_process_id(hwnd) == Some(child.id())
                && window::window_text(hwnd).as_deref() == Some("QemuTransfersReady")
            {
                return Ok(());
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    // This handle belongs to the just-launched child, never another installation.
    child.kill()?;
    child.wait()?;
    Err(io::Error::other("Guest Tools startup timed out"))
}

#[cfg(not(test))]
fn offer_cleanup(root: &Path, current: &Path, previous: &Path, source: &Path) {
    let keep = [current, previous, source];
    let Ok(old) = packages::candidates(root, &keep) else {
        return;
    };
    if old.is_empty() {
        return;
    }
    let count = old.len();
    let question = format!("Guest Tools {VERSION} started. Permanently remove {count} older package(s)?\n\nThe current and previous versions, downloads and unrecognized folders will be kept. Cancel keeps all versions.");
    if super::message_box(&question, window::MB_OKCANCEL | window::MB_ICONINFORMATION)
        != window::IDOK
    {
        return;
    }
    let failures = old
        .iter()
        .filter(|p| packages::remove_package(root, p, &keep).is_err())
        .count();
    if failures > 0 {
        super::message_box(&format!("Could not fully remove {failures} package(s). Close any programs using them and retry setup."), window::MB_ICONERROR);
    }
}

fn install_from(source: &Path) -> io::Result<Option<String>> {
    let _setup = process::setup_instance()?;
    for file in &FILES[..2] {
        packages::plain(&source.join(file), false)?;
    }
    let root = root()?;
    fs::create_dir_all(&root)?;
    plain_directory(root.parent().unwrap())?;
    plain_directory(&root)?;
    let startup = RegistryKey::open_or_create_hkcu(RUN_KEY)?;
    let uninstall = RegistryKey::open_or_create_hkcu(UNINSTALL_KEY)?;
    let previous = registered_version(&root, &startup);
    let installed_version = uninstall.read_string("DisplayVersion");
    if let Some(have) = &installed_version {
        if previous.is_some()
            && compare_versions(have, VERSION) == Some(std::cmp::Ordering::Greater)
        {
            return Err(io::Error::other(format!(
                "Guest Tools {have} is newer than {VERSION}. Use newer setup media."
            )));
        }
    }
    // Standalone updates can reuse the installed VM configuration in place.
    // Never copy it back to distribution media or to the clipboard.
    let mut config = source.join("transfer.conf");
    if !config.try_exists()? {
        config = previous
            .as_ref()
            .ok_or_else(|| {
                io::Error::other(
                    "First installation requires transfer.conf from the attached Guest Tools drive.",
                )
            })?
            .join("transfer.conf");
    }
    packages::plain(&config, false)?;
    let config_contents = fs::read_to_string(&config)?;
    config_valid(&config_contents)?;
    let old_startup = startup.read_raw(RUN_NAME)?;
    let old_uninstall = UNINSTALL_VALUES
        .iter()
        .map(|name| uninstall.read_raw(name))
        .collect::<io::Result<Vec<_>>>()?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let version = root.join(format!("{VERSION}-{stamp}"));
    fs::create_dir(&version)?;
    let mut staged = Vec::new();
    let result = (|| {
        for file in FILES {
            let input = if file == "transfer.conf" {
                config.clone()
            } else {
                source.join(file)
            };
            let output = version.join(file);
            staged.push(output.clone());
            fs::copy(input, &output)?;
            shell::clear_readonly(&output);
        }
        config_valid(&fs::read_to_string(version.join("transfer.conf"))?)?;
        fs::write(version.join("package.owner"), MARKER)?;
        let instance = match process::instance() {
            #[cfg(not(test))]
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                if !close_running_helper(&root, false)? {
                    return Ok(false);
                }
                process::instance()?
            }
            result => result?,
        };
        let registration = (|| -> io::Result<()> {
            uninstall.set_string("DisplayName", "Qemu Guest Tools")?;
            uninstall.set_string("DisplayVersion", VERSION)?;
            uninstall.set_string("InstallLocation", &root.to_string_lossy())?;
            uninstall.set_string(
                "UninstallString",
                &format!("\"{}\" --uninstall", version.join(FILES[1]).display()),
            )?;
            startup.set_string(
                RUN_NAME,
                &format!("\"{}\" --background", version.join(FILES[0]).display()),
            )?;
            drop(instance);
            #[cfg(not(test))]
            start_helper(&version)?;
            Ok(())
        })();
        if let Err(error) = registration {
            let mut failed = startup.restore(RUN_NAME, &old_startup).is_err();
            for (name, value) in UNINSTALL_VALUES.iter().zip(old_uninstall.iter()) {
                failed |= uninstall.restore(name, value).is_err();
            }
            if failed {
                staged.clear();
                return Err(io::Error::other(format!(
                    "{error}. Could not restore registration. Run setup again."
                )));
            }
            #[cfg(not(test))]
            if let Some(old) = &previous {
                if Command::new(old.join(FILES[0]))
                    .arg("--background")
                    .spawn()
                    .is_err()
                {
                    return Err(io::Error::other(format!(
                        "{error}. Previous startup restored. Sign in again to restart Guest Tools."
                    )));
                }
            }
            return Err(error);
        }
        Ok(true)
    })();
    if !matches!(result, Ok(true)) && !staged.is_empty() {
        for path in staged {
            let _ = fs::remove_file(path);
        }
        let _ = fs::remove_file(version.join("package.owner"));
        let _ = fs::remove_dir(&version);
    }
    if !result? {
        return Ok(None);
    }
    #[cfg(not(test))]
    if let Some(old) = &previous {
        offer_cleanup(&root, &version, old, source);
    }
    let mut message = match (previous, installed_version) {
        (None, _) => format!("Guest Tools {VERSION} installed successfully."),
        (Some(_), Some(old))
            if compare_versions(&old, VERSION) == Some(std::cmp::Ordering::Less) =>
        {
            format!("Guest Tools updated successfully from {old} to {VERSION}.")
        }
        _ => format!("Guest Tools updated successfully to version {VERSION}."),
    };
    #[cfg(not(test))]
    if let Some(note) = ensure_graphics_driver(source)? {
        message.push_str("\n\n");
        message.push_str(&note);
    }
    Ok(Some(message))
}

fn compare_versions(left: &str, right: &str) -> Option<std::cmp::Ordering> {
    super::wire::compare_dotted_versions(left, right)
}

#[cfg(not(test))]
fn version_at_least(installed: &str, expected: &str) -> bool {
    match compare_versions(installed, expected) {
        Some(order) => order != std::cmp::Ordering::Less,
        None => installed.trim() == expected.trim(),
    }
}

#[cfg(not(test))]
fn installed_graphics_version() -> Option<String> {
    let mut best: Option<String> = None;
    for index in 0..32u32 {
        let subkey = format!("{DISPLAY_CLASS_KEY}\\{index:04}");
        let Some(key) = RegistryKey::open_read_hklm(&subkey) else {
            continue;
        };
        let is_lightning = key
            .read_string("MatchingDeviceId")
            .is_some_and(|id| id.to_ascii_lowercase().contains(LIGHTNING_PCI_ID))
            || key
                .read_string("DriverDesc")
                .is_some_and(|desc| desc.to_ascii_lowercase().contains("qemu lightning"));
        if is_lightning {
            if let Some(ver) = key.read_string("DriverVersion") {
                let ver = ver.trim().to_owned();
                if !ver.is_empty()
                    && best.as_ref().is_none_or(|cur| {
                        compare_versions(&ver, cur) == Some(std::cmp::Ordering::Greater)
                    })
                {
                    best = Some(ver);
                }
            }
        }
    }
    best
}

#[cfg(not(test))]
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

#[cfg(not(test))]
fn is_test_signing_enabled() -> bool {
    if process::is_test_signing_enabled_nt() {
        return true;
    }
    Command::new(system_tool("bcdedit.exe"))
        .args(["/enum", "{current}"])
        .output()
        .ok()
        .is_some_and(|out| parse_bcdedit_testsigning(&String::from_utf8_lossy(&out.stdout)))
}

#[cfg(not(test))]
fn restore_firmware_fallback_and_cleanup_legacy_run() -> bool {
    let mut reboot = false;
    if let Some(key) =
        RegistryKey::open_write_hklm(r"SYSTEM\CurrentControlSet\Enum\ROOT\BASICDISPLAY\0000")
    {
        if let Some(flags) = key.read_dword("ConfigFlags") {
            if (flags & 1) != 0 && key.set_dword("ConfigFlags", flags & !1).is_ok() {
                reboot = true;
            }
        }
    }
    if let Some(run_hklm) = RegistryKey::open_write_hklm(RUN_KEY) {
        let _ = run_hklm.restore("QemuLightningSingleDisplay", &None);
    }
    reboot
}

/// Elevated in-place PnP graphics driver activation directly from `<media>\driver`.
#[cfg(not(test))]
fn activate_driver_from(driver_dir: &Path) -> i32 {
    for &file in REQUIRED_DRIVER_FILES {
        if !driver_dir.join(file).is_file() {
            return EXIT_MISSING_DRIVER_FILES;
        }
    }
    let mut reboot_required = restore_firmware_fallback_and_cleanup_legacy_run();
    if !is_test_signing_enabled() {
        let ok = Command::new(system_tool("bcdedit.exe"))
            .args(["/set", "testsigning", "on"])
            .status()
            .is_ok_and(|s| s.success());
        return if ok {
            EXIT_REBOOT_TESTSIGN
        } else {
            EXIT_SECUREBOOT_BLOCKED
        };
    }
    let Ok(cert_der) = fs::read(driver_dir.join(DRIVER_CER_NAME)) else {
        return EXIT_MISSING_DRIVER_FILES;
    };
    if process::trust_local_machine_certificate(&cert_der).is_err() {
        return EXIT_CERT_TRUST_FAILED;
    }
    let inf_path = driver_dir.join(DRIVER_INF_NAME);
    let Ok(status) = Command::new(system_tool("pnputil.exe"))
        .arg("/add-driver")
        .arg(&inf_path)
        .arg("/install")
        .status()
    else {
        return EXIT_PNPUTIL_BASE + 1;
    };
    let code = status.code().unwrap_or(1);
    if code != EXIT_OK && code != EXIT_REBOOT_DRIVER && code != EXIT_NO_CHANGE {
        return EXIT_PNPUTIL_BASE + code.clamp(1, 9_999);
    }
    reboot_required |= code == EXIT_REBOOT_DRIVER;
    let _ = window::retire_firmware_basic_display();
    if reboot_required {
        EXIT_REBOOT_DRIVER
    } else {
        EXIT_OK
    }
}

#[cfg(not(test))]
pub fn activate_driver_cli() -> i32 {
    let Ok(exe) = std::env::current_exe() else {
        return EXIT_MISSING_DRIVER_FILES;
    };
    let Some(source) = exe.parent() else {
        return EXIT_MISSING_DRIVER_FILES;
    };
    activate_driver_from(&source.join(DRIVER_DIR_NAME))
}

#[cfg(test)]
pub fn activate_driver_cli() -> i32 {
    EXIT_MISSING_DRIVER_FILES
}

#[cfg(not(test))]
fn ensure_graphics_driver(source: &Path) -> io::Result<Option<String>> {
    let driver_dir = source.join(DRIVER_DIR_NAME);
    let inf_path = driver_dir.join(DRIVER_INF_NAME);
    if !inf_path.is_file() {
        return Ok(None);
    }
    let inf_text = fs::read_to_string(&inf_path)?;
    let expected = parse_inf_driver_version(&inf_text);
    let installed = installed_graphics_version();
    if let (Some(want), Some(have)) = (&expected, &installed) {
        if version_at_least(have, want) {
            return Ok(Some(format!(
                "Qemu-Lightning Graphics Driver {have} is up to date."
            )));
        }
    }
    let want_label = expected.as_deref().unwrap_or("latest");
    let code = if process::is_elevated() {
        activate_driver_from(&driver_dir)
    } else {
        let self_exe = std::env::current_exe()?;
        let Some(raw) = shell::shell_execute_wait(
            Hwnd::NULL,
            "runas",
            &self_exe.to_string_lossy(),
            Some("--activate-driver"),
            Some(&source.to_string_lossy()),
            window::SW_SHOWNORMAL,
        ) else {
            return Ok(Some(
                "Graphics driver elevation was canceled. Run QemuGuestSetup.exe again and approve Administrator access to update the display driver.".into(),
            ));
        };
        raw as i32
    };
    match code {
        EXIT_OK | EXIT_NO_CHANGE => Ok(Some(format!(
            "Qemu-Lightning Graphics Driver {want_label} installed and active."
        ))),
        EXIT_REBOOT_DRIVER => Ok(Some(format!(
            "Qemu-Lightning Graphics Driver {want_label} staged. Restart Windows to finish activating the display update."
        ))),
        EXIT_REBOOT_TESTSIGN => Ok(Some(format!(
            "Windows test-signing has been enabled. Restart Windows, then run QemuGuestSetup.exe again to activate Qemu-Lightning Graphics Driver {want_label}."
        ))),
        EXIT_SECUREBOOT_BLOCKED => Err(io::Error::other(format!(
            "Guest Tools {VERSION} installed, but Windows test-signing is off and Secure Boot blocked bcdedit. Disable Secure Boot in VM settings, restart Windows, and run QemuGuestSetup.exe again."
        ))),
        EXIT_MISSING_DRIVER_FILES => Err(io::Error::other(format!(
            "Guest Tools {VERSION} installed, but the driver folder on the setup media is incomplete."
        ))),
        EXIT_CERT_TRUST_FAILED => Err(io::Error::other(format!(
            "Guest Tools {VERSION} installed, but Windows could not import QemuLightningGraphics.cer into LocalMachine."
        ))),
        other => {
            let detail = if other >= EXIT_PNPUTIL_BASE {
                format!("pnputil exited with code {}", other - EXIT_PNPUTIL_BASE)
            } else {
                format!("exit code {other}")
            };
            Err(io::Error::other(format!(
                "Guest Tools {VERSION} installed and running, but the graphics driver update failed ({detail})."
            )))
        }
    }
}

fn remove_file_if_present(path: &Path) -> io::Result<()> {
    shell::clear_readonly(path);
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn remove_files_keeping(running_setup: Option<&Path>) -> io::Result<String> {
    let _instance = process::instance()?;
    let root = root()?;
    plain_directory(root.parent().unwrap())?;
    plain_directory(&root)?;
    let startup = RegistryKey::open_or_create_hkcu(RUN_KEY)?;
    let uninstall = RegistryKey::open_or_create_hkcu(UNINSTALL_KEY)?;
    // Delete only our values; never clear the shared Windows startup key.
    startup.restore(RUN_NAME, &None)?;
    for entry in fs::read_dir(&root)? {
        let path = entry?.path();

        if owned_directory(&path).is_err() {
            continue;
        }
        let keep_running = running_setup.and_then(Path::parent) == Some(path.as_path());
        remove_file_if_present(&path.join("QemuTransfers.exe"))?;
        remove_file_if_present(&path.join("transfer.conf"))?;
        if !keep_running {
            remove_file_if_present(&path.join("QemuGuestSetup.exe"))?;
            remove_file_if_present(&path.join("package.owner"))?;
            // Unknown files are preserved, as are all downloads outside the package.
            let _ = fs::remove_dir(path);
        }
    }
    for name in UNINSTALL_VALUES {
        uninstall.restore(name, &None)?;
    }
    let _ = fs::remove_dir(root);
    Ok("Guest tools and startup registration removed. Received files have been kept.".into())
}

#[cfg(test)]
fn remove_files() -> io::Result<String> {
    remove_files_keeping(None)
}

/// Remove guest tools and registration in place without copying an executable into Temp.
fn uninstall() -> io::Result<Option<String>> {
    let root = root()?;
    let exe = std::env::current_exe()?;
    owned_directory(exe.parent().unwrap())?;
    if exe.parent().and_then(Path::parent) != Some(root.as_path()) {
        return Err(io::Error::other(
            "Run the installed guest-tools uninstaller",
        ));
    }
    let _setup = process::setup_instance()?;
    #[cfg(not(test))]
    match process::instance() {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            if !close_running_helper(&root, true)? {
                return Ok(None);
            }
        }
        Err(error) => return Err(error),
        Ok(_) => {}
    }
    remove_files_keeping(Some(&exe)).map(Some)
}

pub fn dispatch(argument: Option<&str>) -> io::Result<Option<String>> {
    match argument {
        Some("--uninstall") => uninstall(),
        None | Some("--install") => install(),
        _ => Err(io::Error::other("Unknown setup option")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_inf_driver_version_and_localized_bcdedit_output() {
        assert_eq!(
            parse_inf_driver_version("[Version]\r\nDriverVer=12/31/2026,0.4.0.7 ; comment\r\n"),
            Some("0.4.0.7".to_owned())
        );
        assert_eq!(parse_inf_driver_version("[Version]\r\nClass=Display"), None);
        assert!(parse_bcdedit_testsigning("testsigning             Yes\n"));
        assert!(parse_bcdedit_testsigning("testsigning             Sim\n"));
        assert!(parse_bcdedit_testsigning("testsigning             Sí\n"));
        assert!(!parse_bcdedit_testsigning("testsigning             Não\n"));
    }

    #[test]
    fn unsupported_setup_modes_are_rejected_before_installation() {
        for arg in ["--silent-update", "--install-graphics"] {
            assert!(dispatch(Some(arg)).is_err());
        }
    }

    #[test]
    fn per_user_install_update_and_uninstall_keep_downloads() {
        let previous = std::env::var_os("LOCALAPPDATA");
        let fixture =
            std::env::temp_dir().join(format!("qemu-setup-validation-{}", std::process::id()));
        fs::create_dir_all(&fixture).unwrap();
        std::env::set_var("LOCALAPPDATA", &fixture);
        let source = fixture.join("media");
        fs::create_dir_all(&source).unwrap();
        for name in FILES {
            fs::write(source.join(name), b"fixture executable").unwrap();
        }
        fs::write(
            source.join("transfer.conf"),
            "10.0.2.2:12345\n0123456789abcdef0123456789abcdef\n",
        )
        .unwrap();
        let downloads = fixture.join("received-user-file.txt");
        fs::write(&downloads, "preserve me").unwrap();
        assert!(install_from(&source).unwrap().unwrap().contains("installed successfully"));
        let startup = RegistryKey::open_or_create_hkcu(RUN_KEY).unwrap();
        let first = startup.read_raw(RUN_NAME).unwrap();
        assert!(first.is_some());
        fs::remove_file(source.join("transfer.conf")).unwrap();
        assert!(install_from(&source).unwrap().unwrap().contains("updated successfully"));
        let updated = startup.read_raw(RUN_NAME).unwrap();
        assert_ne!(first, updated);
        fs::write(source.join("transfer.conf"), "bad configuration").unwrap();
        assert!(install_from(&source).is_err());
        assert_eq!(updated, startup.read_raw(RUN_NAME).unwrap());
        let instance = process::instance().unwrap();
        assert!(remove_files().is_err());
        drop(instance);
        remove_files().unwrap();
        assert!(startup.read_raw(RUN_NAME).unwrap().is_none());
        assert!(!root().unwrap().exists());
        assert_eq!(fs::read_to_string(downloads).unwrap(), "preserve me");
        if let Some(previous) = previous {
            std::env::set_var("LOCALAPPDATA", previous);
        } else {
            std::env::remove_var("LOCALAPPDATA");
        }
        fs::remove_dir_all(fixture).unwrap();
    }
}
