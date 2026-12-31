//! Mount only a verified USB filesystem. UDisks chooses the actual mount point.
use super::{check, is_protected_mount, read, scan, HostDevice, UsbDevice};
use anyhow::{bail, ensure, Context, Result};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

fn user_filesystem(data: &str) -> bool {
    data.lines().any(|l| l == "E:ID_FS_USAGE=filesystem")
        && !data
            .lines()
            .any(|l| matches!(l, "E:UDISKS_IGNORE=1" | "E:UDISKS_SYSTEM=1"))
}

fn eligible(block: &str) -> bool {
    let Some(name) = Path::new(block).file_name() else {
        return false;
    };
    let Some(dev) = read(&Path::new("/sys/class/block").join(name), "dev") else {
        return false;
    };
    fs::read_to_string(format!("/run/udev/data/b{dev}")).is_ok_and(|data| user_filesystem(&data))
}

fn mount_block(block: &str) -> Result<()> {
    let out = Command::new("udisksctl")
        .args(["mount", "--block-device", block, "--no-user-interaction"])
        .output()
        .context("Could not start udisksctl. Install udisks2 to mount USB drives.")?;
    ensure!(
        out.status.success(),
        "Could not mount {block}. {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(())
}

fn mounted(device: &UsbDevice) -> Result<Option<PathBuf>> {
    ensure!(
        device.is_storage,
        "The selected USB device is not a storage drive."
    );
    ensure!(
        !device.mount_points.iter().any(|p| is_protected_mount(p)),
        "This USB drive contains a protected host mount."
    );
    match device.mount_points.as_slice() {
        [] => Ok(None),
        [path] if path.is_dir() => Ok(Some(path.clone())),
        [_] => bail!("The USB mount is no longer accessible. Refresh USB devices."),
        _ => bail!("Several volumes are mounted. Leave only the volume you want to share mounted."),
    }
}

pub(crate) fn mount_for_sharing(target: &UsbDevice) -> Result<(UsbDevice, PathBuf)> {
    // USB passthrough detaches the kernel storage driver. Wait for block nodes
    // and udev filesystem metadata to return after QMP releases the device.
    let deadline = Instant::now() + Duration::from_secs(5);
    mount_checked(target, scan, eligible, mount_block, || {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(150));
        true
    })
}

fn mount_checked(
    target: &UsbDevice,
    mut rescan: impl FnMut() -> Result<Vec<HostDevice>>,
    is_data: impl Fn(&str) -> bool,
    mount: impl FnOnce(&str) -> Result<()>,
    mut retry: impl FnMut() -> bool,
) -> Result<(UsbDevice, PathBuf)> {
    let block = loop {
        let live = check(&rescan()?, target)?.device;
        if let Some(path) = mounted(&live)? {
            return Ok((live, path));
        }
        let mut candidates = live.block_devices.iter().filter(|b| is_data(b));
        match (candidates.next(), candidates.next()) {
            (Some(b), None) => break b.clone(),
            (None, _) if retry() => continue,
            (None, _) => bail!("No mountable USB filesystem found. Unlock or mount the volume in Files, then retry."),
            _ => bail!("Several USB volumes are available. Mount the one you want in Files, then retry."),
        }
    };
    let result = mount(&block);
    // A desktop automounter may have won the race. Always verify the kernel's
    // mount table and USB identity, never parse localized command output.
    let live = check(&rescan()?, target)?.device;
    ensure!(
        live.block_devices.contains(&block),
        "USB volume changed during mounting."
    );
    if let Some(path) = mounted(&live)? {
        return Ok((live, path));
    }
    result?;
    bail!("The USB filesystem did not appear in the host mount table. Refresh USB devices.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive() -> UsbDevice {
        UsbDevice {
            vendor: 0x174c,
            product: 0x55aa,
            bus: 2,
            address: 3,
            is_storage: true,
            serial: Some("unit1".into()),
            block_devices: ["/dev/sda", "/dev/sda1", "/dev/sda2"]
                .map(String::from)
                .into(),
            ..Default::default()
        }
    }

    fn host(d: &UsbDevice) -> Vec<HostDevice> {
        vec![HostDevice {
            device: d.clone(),
            reserved: false,
        }]
    }

    #[test]
    fn usb_reconnect_uses_current_address_and_rejects_ambiguous_matches() {
        use crate::usb::reconnect_target;
        let mut saved = drive();
        let mut current = host(&saved);
        current[0].device.address += 1;
        assert_eq!(reconnect_target(&saved, &current).unwrap().address, 4);
        current[0].reserved = true;
        assert!(reconnect_target(&saved, &current).is_none());
        current[0].reserved = false;
        current.push(current[0].clone());
        assert!(reconnect_target(&saved, &current).is_none());
        saved.serial = None;
        assert!(reconnect_target(&saved, &host(&saved)).is_none());
    }

    #[test]
    fn samsung_data_partition_is_mounted_once_after_driver_rebind() {
        let d = drive();
        let mut captured = d.clone();
        captured.block_devices.clear();
        let volume = tempfile::tempdir().unwrap();
        let mut mounted = d.clone();
        mounted.mount_points.push(volume.path().into());
        let mut scans = [host(&captured), host(&d), host(&mounted)].into_iter();
        let data = |b: &str| {
            user_filesystem(match b {
                "/dev/sda1" => "E:UDISKS_IGNORE=1",
                "/dev/sda2" => "E:ID_FS_USAGE=filesystem\nE:ID_FS_TYPE=ntfs\nE:UDISKS_IGNORE=0",
                _ => "",
            })
        };
        let result = mount_checked(
            &captured,
            || Ok(scans.next().unwrap()),
            data,
            |b| {
                assert_eq!(b, "/dev/sda2");
                Ok(())
            },
            || true,
        )
        .unwrap();
        assert_eq!(result, (mounted, volume.path().to_owned()));
        assert!(!user_filesystem(
            "E:ID_FS_USAGE=filesystem\nE:UDISKS_SYSTEM=1"
        ));
        assert!(!user_filesystem("E:ID_FS_USAGE=crypto"));
        assert!(!user_filesystem(
            "E:ID_FS_USAGE=filesystem\nE:UDISKS_IGNORE=1"
        ));
    }

    #[test]
    fn already_mounted_uses_verified_path_without_running_udisks() {
        let mut d = drive();
        let volume = tempfile::tempdir().unwrap();
        d.mount_points.push(volume.path().into());
        let (_, path) = mount_checked(
            &drive(),
            || Ok(host(&d)),
            |_| panic!(),
            |_| panic!(),
            || false,
        )
        .unwrap();
        assert_eq!(path, volume.path());
    }

    #[test]
    fn protected_ambiguous_or_missing_volumes_are_never_mounted() {
        let mut d = drive();
        d.mount_points.push("/".into());
        assert!(mount_checked(&d, || Ok(host(&d)), |_| true, |_| panic!(), || false).is_err());
        d.mount_points.clear();
        for usable in [true, false] {
            assert!(
                mount_checked(&d, || Ok(host(&d)), |_| usable, |_| panic!(), || false).is_err()
            );
        }
    }

    #[test]
    fn failed_udisks_or_replaced_media_do_not_become_shares() {
        let d = drive();
        let result = mount_checked(
            &d,
            || Ok(host(&d)),
            |b| b == "/dev/sda2",
            |_| bail!("busy"),
            || false,
        );
        assert_eq!(result.unwrap_err().to_string(), "busy");
        let mut other = d.clone();
        other.serial = Some("unit2".into());
        let volume = tempfile::tempdir().unwrap();
        other.mount_points.push(volume.path().into());
        let mut scans = [host(&d), host(&other)].into_iter();
        let result = mount_checked(
            &d,
            || Ok(scans.next().unwrap()),
            |b| b == "/dev/sda2",
            |_| Ok(()),
            || false,
        );
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("different USB unit"));
    }
}
