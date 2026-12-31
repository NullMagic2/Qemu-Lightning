//! Build per-VM guest tools media from the current runtime, independently of the TCP listener.
use anyhow::{bail, ensure, Context, Result};
use lightning_protocol::sha256::digest_reader_hex;
use std::{fs, path::Path, process::Command};

fn collect_driver_files(
    dir: &Path,
    rel_prefix: &str,
    out: &mut Vec<(String, Vec<u8>)>,
) -> Result<()> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir).with_context(|| format!("Failed reading {}", dir.display()))? {
        let entry = entry?;
        entries.push(entry.path());
    }
    entries.sort();
    for path in entries {
        let meta = fs::symlink_metadata(&path)?;
        ensure!(!meta.file_type().is_symlink(), "Refusing symlink in driver media: {}", path.display());
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .context("Non-UTF-8 driver package filename")?;
        let rel = format!("{rel_prefix}/{name}");
        if meta.is_dir() {
            collect_driver_files(&path, &rel, out)?;
        } else if meta.is_file() {
            if name.to_ascii_lowercase().ends_with(".exe") {
                bail!("Refusing decoupled executable in driver media: {rel}");
            }
            out.push((
                rel,
                fs::read(&path).with_context(|| format!("Failed reading {}", path.display()))?,
            ));
        }
    }
    Ok(())
}

pub(crate) fn prepare(tools: &Path, root: &Path, configuration: String, force: bool) -> Result<()> {
    let mut files: Vec<(String, Vec<u8>)> = vec![
        (
            "QemuTransfers.exe".to_owned(),
            fs::read(tools.join("QemuTransfers.exe"))
                .context("Build the Windows transfer helper first")?,
        ),
        (
            "QemuGuestSetup.exe".to_owned(),
            fs::read(tools.join("QemuGuestSetup.exe"))
                .context("Rebuild guest tools to include the installer")?,
        ),
        ("transfer.conf".to_owned(), configuration.into_bytes()),
    ];
    let driver_dir = tools.join("driver");
    if driver_dir.join("QemuLightningGraphics.inf").is_file() {
        collect_driver_files(&driver_dir, "driver", &mut files)?;
    }
    // No AutoRun or version trigger for legacy helpers. Only the user can start setup.
    let mut digest = lightning_protocol::sha256::Sha256::new();
    for (name, contents) in &files {
        ensure!(!contents.is_empty(), "Empty guest tools file: {name}");
        digest.update(name.as_bytes());
        digest.update(&(contents.len() as u64).to_le_bytes());
        digest.update(contents);
    }
    let signature = digest.finalize_hex();
    let iso = root.join("helper.iso");
    let stamp = root.join("helper.sha256");
    // A matching input stamp alone cannot distinguish a stale or truncated ISO.
    if !force && iso.is_file() {
        if let Ok(saved) = fs::read_to_string(&stamp) {
            if let Some((inputs, image)) = saved.split_once(' ') {
                if inputs == signature && image == digest_reader_hex(&mut fs::File::open(&iso)?)? {
                    return Ok(());
                }
            }
        }
    }
    let staging = tempfile::tempdir_in(root)?;
    let media = staging.path().join("media");
    fs::create_dir(&media)?;
    for (name, contents) in files {
        let dst = media.join(&name);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(dst, contents)?;
    }
    let output = staging.path().join("helper.iso");
    let result = Command::new("xorriso")
        .args([
            "-as",
            "mkisofs",
            "-quiet",
            "-J",
            "-R",
            "-V",
            "QEMU_TRANSFERS",
            "-o",
        ])
        .arg(&output)
        .arg(&media)
        .output()
        .context("Creating the guest tools CD requires xorriso")?;
    ensure!(
        result.status.success(),
        "Could not create helper ISO: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    let image = digest_reader_hex(&mut fs::File::open(&output)?)?;
    fs::rename(output, iso)?;
    fs::write(
        staging.path().join("helper.sha256"),
        format!("{signature} {image}"),
    )?;
    fs::rename(staging.path().join("helper.sha256"), stamp)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_cd_tracks_binaries_and_signed_driver_folder_without_decoupled_exes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let setup = root.join("QemuGuestSetup.exe");
        let helper = root.join("QemuTransfers.exe");
        let iso = root.join("helper.iso");
        let make = |force| prepare(root, root, "test configuration".to_owned(), force);
        fs::write(&setup, b"setup one").unwrap();
        fs::write(&helper, b"helper one").unwrap();
        make(true).unwrap();
        let first = fs::read(&iso).unwrap();
        fs::write(&setup, b"setup two").unwrap();
        make(false).unwrap();
        let second = fs::read(&iso).unwrap();
        assert_ne!(first, second);
        fs::write(&helper, b"helper two").unwrap();
        make(false).unwrap();
        let third = fs::read(&iso).unwrap();
        assert_ne!(second, third);

        let driver = root.join("driver");
        fs::create_dir(&driver).unwrap();
        fs::write(driver.join("QemuLightningGraphics.inf"), b"[Version]\r\nDriverVer=12/31/2026,0.4.0.7\r\n").unwrap();
        fs::write(driver.join("QemuLightningGraphics.cat"), b"catalog-bytes").unwrap();
        make(false).unwrap();
        let fourth = fs::read(&iso).unwrap();
        assert_ne!(third, fourth);

        let out = root.join("extracted");
        assert!(Command::new("xorriso")
            .args(["-osirrox", "on", "-indev"])
            .arg(&iso)
            .args(["-extract", "/"])
            .arg(&out)
            .output()
            .unwrap()
            .status
            .success());
        for file in [&setup, &helper] {
            assert_eq!(
                fs::read(out.join(file.file_name().unwrap())).unwrap(),
                fs::read(file).unwrap()
            );
        }
        assert_eq!(fs::read_dir(&out).unwrap().count(), 4);
        assert_eq!(fs::read_to_string(out.join("transfer.conf")).unwrap(), "test configuration");
        assert_eq!(fs::read(out.join("driver/QemuLightningGraphics.cat")).unwrap(), b"catalog-bytes");

        // Any decoupled .exe inside driver/ is strictly rejected.
        fs::write(driver.join("QemuGraphicsSetup.exe"), b"forbidden").unwrap();
        assert!(make(true).is_err());
        fs::remove_file(driver.join("QemuGraphicsSetup.exe")).unwrap();

        fs::remove_file(setup).unwrap();
        assert!(make(false).is_err());
        assert!(make(true).is_err());
    }
}
