//! Inventory versioned, per-user Guest Tools packages for optional cleanup.
//! Never traverse a directory tree or delete a name outside the package manifest.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const MARKER: &str = "Qemu user guest tools v1\n";
pub const FILES: [&str; 3] = ["QemuTransfers.exe", "QemuGuestSetup.exe", "transfer.conf"];

pub fn plain(path: &Path, directory: bool) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other("Redirected package path"));
        }
    }
    if (directory && meta.is_dir()) || (!directory && meta.is_file()) {
        Ok(())
    } else {
        Err(io::Error::other("Unexpected package entry"))
    }
}

pub fn owned_directory(path: &Path) -> io::Result<()> {
    plain(path, true)?;
    let marker = path.join("package.owner");
    plain(&marker, false)?;
    if fs::metadata(&marker)?.len() != MARKER.len() as u64 || fs::read(marker)? != MARKER.as_bytes()
    {
        return Err(io::Error::other("Unrecognized guest-tools directory"));
    }
    Ok(())
}

fn standard_package(path: &Path) -> io::Result<()> {
    owned_directory(path)?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let (version, stamp) = name.split_once('-').unwrap_or_default();
    if !(3..=4).contains(&version.split('.').count())
        || version.split('.').any(|s| s.parse::<u32>().is_err())
        || stamp.parse::<u64>().is_err()
    {
        return Err(io::Error::other("Unexpected directory name"));
    }
    for file in FILES {
        plain(&path.join(file), false)?;
    }
    if fs::read_dir(path)?.count() != FILES.len() + 1 {
        return Err(io::Error::other("Extra files in package"));
    }
    Ok(())
}

pub fn candidates(root: &Path, keep: &[&Path]) -> io::Result<Vec<PathBuf>> {
    plain(root, true)?;
    let mut paths = Vec::new();
    for entry in fs::read_dir(root)? {
        let path = entry?.path();
        if !keep.contains(&path.as_path()) && standard_package(&path).is_ok() {
            paths.push(path);
        }
    }
    Ok(paths)
}

pub fn remove_package(root: &Path, path: &Path, keep: &[&Path]) -> io::Result<()> {
    if path.parent() != Some(root) || keep.contains(&path) {
        return Err(io::Error::other("Protected package"));
    }
    plain(root, true)?;
    standard_package(path)?;
    for file in FILES {
        fs::remove_file(path.join(file))?;
    }
    fs::remove_file(path.join("package.owner"))?;
    fs::remove_dir(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cleanup_rechecks_ownership_and_preserves_rollback_and_user_files() {
        let root = std::env::temp_dir().join(format!(
            "ql-packages-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let package = |name: &str| {
            let p = root.join(name);
            fs::create_dir(&p).unwrap();
            fs::write(p.join("package.owner"), MARKER).unwrap();
            for file in FILES {
                fs::write(p.join(file), b"fixture").unwrap();
            }
            p
        };
        let current = package("0.3.0.52-500");
        let previous = package("0.3.0-400");
        let old = package("0.3.0-300");
        let mixed = package("0.3.0-200");
        let unknown = package("0.3.0-100");
        let other = package("Downloads");
        fs::write(mixed.join("user.txt"), b"keep").unwrap();
        fs::write(unknown.join("package.owner"), b"unknown").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&previous, root.join("0.3.0-123")).unwrap();
        let keep = [current.as_path(), previous.as_path()];
        assert_eq!(candidates(&root, &keep).unwrap(), [old.clone()]);
        fs::write(old.join("extra"), b"new").unwrap();
        assert!(remove_package(&root, &old, &keep).is_err());
        fs::remove_file(old.join("extra")).unwrap();
        remove_package(&root, &old, &keep).unwrap();
        assert!(!old.exists());
        for retained in [&current, &previous, &mixed, &unknown, &other] {
            assert!(remove_package(&root, retained, &keep).is_err());
            assert!(retained.join(FILES[0]).exists());
        }
        fs::remove_dir_all(root).unwrap();
    }
}
