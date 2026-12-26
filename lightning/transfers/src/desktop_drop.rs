//! Windows desktop drops use the same bounded tree copier as clipboard transfers.
//! Publish a complete item without merging with, or replacing, a previous drop.
use lightning_protocol::wire;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

fn copy_name(original: &str, directory: bool, index: u32) -> String {
    if index == 1 {
        return original.to_owned();
    }
    if !directory {
        if let Some((stem, ext)) = original.rsplit_once('.').filter(|(s, _)| !s.is_empty()) {
            return format!("{stem} ({index}).{ext}");
        }
    }
    format!("{original} ({index})")
}

/// Stage on the desktop volume, even when the known folder has been redirected.
/// The caller supplies a no-replace rename. A separate existence check would race Explorer.
pub fn publish(
    desktop: &Path,
    source: &Path,
    rename_new: impl Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let (entries, _) = wire::collect_local_tree(
        &[source.to_owned()],
        wire::MAX_CLIPBOARD_FILES,
        wire::MAX_FILE_BYTES,
    )?;
    let directory = entries[0].source.is_none();
    let name = &entries[0].relative_path;
    let stage = desktop.join(format!(
        ".qemu-drop-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos()
    ));
    fs::create_dir(&stage)?;
    let result = (|| {
        #[cfg(windows)]
        super::win32::shell::hide_staging_directory(&stage);
        wire::copy_collected_tree(&entries, &stage, wire::MAX_FILE_BYTES)?;
        let staged = stage.join(name);
        for index in 1..=10000 {
            let destination = desktop.join(copy_name(name, directory, index));
            match rename_new(&staged, &destination) {
                Ok(()) => return Ok(destination),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                // Windows may report access denied for file/folder name collisions.
                Err(_) if destination.try_exists().unwrap_or(false) => continue,
                Err(e) => return Err(e),
            }
        }
        Err(wire::fail("Too many desktop copies with the same name"))
    })();
    let _ = fs::remove_dir_all(stage);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_desktop_drops_keep_every_copy_and_source() {
        let root = std::env::temp_dir().join(format!("ql-drop-test-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let desktop = root.join("Desktop");
        let source = root.join("Nova pasta");
        fs::create_dir(&desktop).unwrap();
        fs::create_dir(&source).unwrap();
        fs::create_dir(desktop.join("Nova pasta")).unwrap();
        fs::write(desktop.join("Nova pasta/existing"), b"keep").unwrap();
        #[cfg(windows)]
        let rename = crate::win32::shell::rename_new;
        #[cfg(not(windows))]
        let rename = |from: &Path, to: &Path| {
            if to.try_exists()? {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(from, to)
        };
        for number in 2..=5 {
            let dest = publish(&desktop, &source, rename).unwrap();
            assert_eq!(dest, desktop.join(format!("Nova pasta ({number})")));
            assert_eq!(fs::read_dir(dest).unwrap().count(), 0);
        }
        fs::create_dir(source.join("Empty")).unwrap();
        fs::write(source.join("ação.txt"), b"copy").unwrap();
        let dest = publish(&desktop, &source, rename).unwrap();
        assert!(dest.join("Empty").is_dir());
        assert_eq!(fs::read(dest.join("ação.txt")).unwrap(), b"copy");
        assert_eq!(
            fs::read(desktop.join("Nova pasta/existing")).unwrap(),
            b"keep"
        );
        let file = source.join("ação.txt");
        publish(&desktop, &file, rename).unwrap();
        let second = publish(&desktop, &file, rename).unwrap();
        assert_eq!(second, desktop.join("ação (2).txt"));
        assert_eq!(fs::read(&file).unwrap(), b"copy");
        assert!(publish(&desktop, &file, |_, _| Err(
            io::ErrorKind::PermissionDenied.into()
        ))
        .is_err());
        assert_eq!(fs::read_dir(&desktop).unwrap().count(), 8);
        fs::remove_dir_all(root).unwrap();
    }
}
