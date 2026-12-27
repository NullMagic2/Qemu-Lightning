//! Module: lightning.manager.storage
//! Purpose: Persist the VM catalog atomically and operate on offline disk images.
//! Created: 2026-10-08
//! Architecture: Reads atomic snapshots and serializes writers with bounded flocks on manager.lock
//! so multiple manager sessions can share one library concurrently without corrupting machines.json.
//! Runtime must establish that disks are offline before modifying images.
use crate::model::{Catalog, Machine, LIBRARY_BUSY, SCHEMA_VERSION};
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::{Path, PathBuf},
    process::Command,
};

pub struct Store {
    pub root: PathBuf,
    pub catalog: Catalog,
}

/// Short-lived flock on manager.lock, held only during an update or its preflight.
///
/// flock belongs to the open file description, not to one descriptor. A child forked by
/// any thread (for example a QEMU or helper launch) shares that description until its exec
/// closes the close-on-exec copy, so closing our descriptor alone could leave the lock held
/// for that window. Drop therefore unlocks the description explicitly.
struct CatalogLock {
    file: File,
}

impl CatalogLock {
    fn open_lock_file(path: &Path) -> Result<File> {
        Ok(OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)?)
    }

    fn acquire(path: &Path, mode: libc::c_int) -> Result<Self> {
        use std::time::{Duration, Instant};
        let file = Self::open_lock_file(path)?;
        // A durable save syncs both the file and directory. Allow for a slow
        // sync, but never wait indefinitely on an older manager's session lock.
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if unsafe { libc::flock(file.as_raw_fd(), mode | libc::LOCK_NB) } == 0 {
                return Ok(Self { file });
            }
            let error = std::io::Error::last_os_error();
            if !matches!(
                error.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
            ) {
                return Err(error.into());
            }
            if Instant::now() >= deadline {
                if let Some(pid) = Self::blocker(&file, mode) {
                    bail!("{LIBRARY_BUSY}\n\nPID {pid}");
                }
                bail!("{LIBRARY_BUSY}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    // Diagnostic only. The kernel lock remains authoritative even if procfs
    // is restricted, or the owner exits between the failed flock and this read.
    fn blocker(file: &File, mode: libc::c_int) -> Option<u32> {
        use std::os::unix::fs::MetadataExt;
        let meta = file.metadata().ok()?;
        let key = format!(
            "{:02x}:{:02x}:{}",
            libc::major(meta.dev()),
            libc::minor(meta.dev()),
            meta.ino()
        );
        Self::blocking_pid(&fs::read_to_string("/proc/locks").ok()?, &key, mode)
    }

    fn blocking_pid(locks: &str, key: &str, mode: libc::c_int) -> Option<u32> {
        locks.lines().find_map(|line| {
            // A queued waiter has "->" in place of the lock type.
            let mut fields = line.split_whitespace().skip(1);
            if fields.next()? != "FLOCK" || fields.next()? != "ADVISORY" {
                return None;
            }
            match fields.next()? {
                "WRITE" => (),
                "READ" if mode == libc::LOCK_EX => (),
                _ => return None,
            }
            let pid = fields.next()?.parse::<u32>().ok()?;
            (pid != 0 && fields.next()? == key).then_some(pid)
        })
    }

    fn exclusive(path: &Path) -> Result<Self> {
        Self::acquire(path, libc::LOCK_EX)
    }

    #[cfg(test)]
    fn try_exclusive(path: &Path) -> Result<Self> {
        let file = Self::open_lock_file(path)?;
        ensure!(
            unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0,
            "Another manager is updating this library."
        );
        Ok(Self { file })
    }
}

impl Drop for CatalogLock {
    fn drop(&mut self) {
        // Unlocking cannot fail for a valid descriptor that this value owns.
        unsafe { libc::flock(self.file.as_raw_fd(), libc::LOCK_UN) };
    }
}

impl Store {
    fn lock_path(root: &Path) -> PathBuf {
        root.join("manager.lock")
    }

    // Writers publish the complete document by atomic rename. Opening one
    // file gives readers a consistent snapshot even during a pending update.
    fn read_catalog(root: &Path) -> Result<Catalog> {
        let path = root.join("machines.json");
        let catalog: Catalog = if path.exists() {
            serde_json::from_slice(&fs::read(path)?)?
        } else {
            Catalog::default()
        };
        ensure!(
            catalog.version == SCHEMA_VERSION,
            "Unsupported library version; no changes were made."
        );
        for machine in &catalog.machines {
            machine.validate()?;
        }
        let mut ids: Vec<_> = catalog.machines.iter().map(|m| m.id).collect();
        ids.sort();
        ids.dedup();
        ensure!(
            ids.len() == catalog.machines.len(),
            "Duplicate VM identity in catalog"
        );
        Ok(catalog)
    }

    pub fn open(root: &Path) -> Result<Self> {
        ensure!(!root.is_symlink(), "Data directory must not be a symlink");
        fs::create_dir_all(root)?;
        let root = root.canonicalize()?;
        let catalog = Self::read_catalog(&root)?;
        Ok(Self { root, catalog })
    }

    /// Refresh the in-memory catalog from disk so changes made by another manager session appear.
    pub fn reload(&mut self) -> Result<()> {
        self.catalog = Self::read_catalog(&self.root)?;
        Ok(())
    }

    // Check for a busy writer before doing work such as creating a disk or
    // hotplugging a device. Save/remove still take their own exclusive lock.
    pub(crate) fn reload_for_update(&mut self) -> Result<()> {
        let _lock = CatalogLock::acquire(&Self::lock_path(&self.root), libc::LOCK_SH)?;
        self.reload()
    }

    fn persist(&self, machines: Vec<Machine>) -> Result<()> {
        let catalog = Catalog {
            version: SCHEMA_VERSION,
            machines,
        };
        let mut temporary = tempfile::NamedTempFile::new_in(&self.root)?;
        serde_json::to_writer_pretty(&mut temporary, &catalog)?;
        temporary.write_all(b"\n")?;
        temporary.as_file().sync_all()?;
        temporary.persist(self.root.join("machines.json"))?;
        File::open(&self.root)?.sync_all()?;
        Ok(())
    }

    /// A field edit must read and change the same snapshot under the writer lock.
    /// A second manager may have updated or removed this VM since preflight.
    pub(crate) fn edit_machine(
        &mut self,
        id: uuid::Uuid,
        edit: impl FnOnce(&mut Machine) -> Result<()>,
    ) -> Result<()> {
        let _lock = CatalogLock::exclusive(&Self::lock_path(&self.root))?;
        let mut next = Self::read_catalog(&self.root)?.machines;
        let machine = next
            .iter_mut()
            .find(|machine| machine.id == id)
            .context("VM no longer exists in this library")?;
        edit(machine)?;
        machine.validate()?;
        self.persist(next.clone())?;
        self.catalog.machines = next;
        Ok(())
    }

    pub fn save(&mut self, machine: Machine) -> Result<()> {
        machine.validate()?;
        let _lock = CatalogLock::exclusive(&Self::lock_path(&self.root))?;
        let mut next = Self::read_catalog(&self.root)?.machines;

        if let Some(old) = next.iter_mut().find(|old| old.id == machine.id) {
            *old = machine;
        } else {
            next.push(machine);
        }
        self.persist(next.clone())?;
        self.catalog.machines = next;
        Ok(())
    }

    pub fn remove(&mut self, id: uuid::Uuid) -> Result<()> {
        let _lock = CatalogLock::exclusive(&Self::lock_path(&self.root))?;
        let next: Vec<_> = Self::read_catalog(&self.root)?
            .machines
            .into_iter()
            .filter(|m| m.id != id)
            .collect();
        self.persist(next.clone())?;
        self.catalog.machines = next;
        Ok(())
    }
}

pub fn image_command(binary: &Path, arguments: &[&str], paths: &[&Path]) -> Result<String> {
    let result = Command::new(binary)
        .args(arguments)
        .args(paths)
        .output()
        .context("Could not run qemu-img")?;

    if !result.status.success() {
        bail!(
            "Disk operation failed: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    Ok(String::from_utf8(result.stdout)?)
}

pub fn inspect(binary: &Path, path: &Path) -> Result<Value> {
    ensure!(
        path.is_file(),
        "Disk image does not exist: {}",
        path.display()
    );
    Ok(serde_json::from_str(&image_command(
        binary,
        &["info", "--output=json"],
        &[path],
    )?)?)
}

/// Inspect an existing disk or definition without booting a guest or modifying its storage.
pub fn open_machine(image_tool: &Path, path: &Path) -> Result<Machine> {
    use std::io::Read;
    const MAX_DEFINITION_BYTES: u64 = 1024 * 1024;
    let path = path
        .canonicalize()
        .context("The selected VM file could not be opened")?;
    let mut machine = if path.extension().and_then(|v| v.to_str()) == Some("json") {
        let mut bytes = Vec::new();
        File::open(&path)?
            .take(MAX_DEFINITION_BYTES + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_DEFINITION_BYTES,
            "VM definition exceeds the size limit"
        );
        let mut machine: Machine =
            serde_json::from_slice(&bytes).context("Choose an exported Qemu machine definition")?;
        let directory = path.parent().context("Missing VM directory")?;

        for disk in &mut machine.disks {
            if disk.path.is_relative() {
                disk.path = directory.join(&disk.path);
            }
        }
        for path in machine
            .optical
            .iter_mut()
            .chain(machine.floppies.iter_mut().map(|disk| &mut disk.path))
        {
            if path.is_relative() {
                *path = directory.join(&*path);
            }
        }
        if let Some(iso) = machine.iso.as_mut() {
            if iso.is_relative() {
                *iso = directory.join(&*iso);
            }
        }
        machine
    } else {
        let info = inspect(image_tool, &path)?;
        let format = info["format"].as_str().context("Disk format missing")?;
        ensure!(
            matches!(format, "raw" | "qcow2"),
            "Choose a raw or qcow2 disk image"
        );
        let name = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let mut machine = Machine::new(name);
        machine.disks.push(crate::model::Disk {
            kind: crate::model::DiskKind::Hdd,
            path,
            format: format.into(),
            read_only: false,
        });
        machine
    };
    machine.owner_uid = Some(crate::model::current_uid());
    machine.validate()?;
    Ok(machine)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_diagnostic_identifies_only_a_conflicting_owner() {
        let locks = "1: -> FLOCK ADVISORY WRITE 11 103:05:42 0 EOF\n\
                     2: POSIX ADVISORY WRITE 12 103:05:42 0 EOF\n\
                     3: FLOCK ADVISORY WRITE 13 103:06:42 0 EOF\n\
                     4: FLOCK ADVISORY READ 14 103:05:42 0 EOF\n\
                     5: FLOCK ADVISORY WRITE 15 103:05:421 0 EOF";
        let owner = |text: &str, mode| CatalogLock::blocking_pid(text, "103:05:42", mode);
        assert_eq!(owner(locks, libc::LOCK_SH), None);
        assert_eq!(owner(locks, libc::LOCK_EX), Some(14));
        assert_eq!(
            owner("6: FLOCK ADVISORY WRITE 16 103:05:42 0 EOF", libc::LOCK_SH),
            Some(16)
        );
        assert_eq!(owner("", libc::LOCK_EX), None);
    }

    #[test]
    fn catalog_start_waits_for_slow_save_and_uses_fresh_definition() {
        use crate::model::{Action, Firmware, Network, Request};
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        let mut vm = Machine::new("Test".into());
        vm.firmware = Firmware::Bios;
        vm.network = Network::None;
        vm.tpm = false;
        store.save(vm.clone()).unwrap();
        let mut backend = crate::backend::Backend::new(dir.path(), dir.path().into()).unwrap();
        let lock = CatalogLock::try_exclusive(&Store::lock_path(dir.path())).unwrap();
        vm.name = "Updated".into();
        let updated = vm.clone();
        let writer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(650));
            store.persist(vec![updated]).unwrap();
            drop(lock);
        });
        // No emulator in this disposable directory. Reaching spawn proves
        // Start completed its checks without launching a real guest.
        let result = backend.handle(Request::Action {
            id: vm.id,
            action: Action::Start,
        });
        writer.join().unwrap();
        let error = result.err().expect("missing test emulator");
        assert_eq!(
            error.downcast_ref::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::NotFound
        );
        assert!(backend.directory(&vm).join("qemu.log").exists());
        assert_eq!(backend.machine(vm.id).unwrap(), vm);
    }

    #[test]
    fn busy_catalog_preserves_display_access_and_blocks_changes() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        let machine = Machine::new("Test".into());
        store.save(machine.clone()).unwrap();
        let lock = CatalogLock::try_exclusive(&Store::lock_path(dir.path())).unwrap();
        let mut backend = crate::backend::Backend::new(dir.path(), dir.path().into()).unwrap();
        let crate::model::Reply::Machines(views) =
            backend.handle(crate::model::Request::List).unwrap()
        else {
            panic!("missing catalog snapshot")
        };
        assert_eq!(views[0].machine, machine);
        use crate::model::{Action, Request};
        for action in [
            Action::Pause,
            Action::Resume,
            Action::Reset,
            Action::Shutdown,
            Action::PowerOff,
        ] {
            let result = backend.handle(Request::Action {
                id: machine.id,
                action,
            });
            let error = result.err().expect("no running guest");
            assert!(!error.to_string().starts_with(LIBRARY_BUSY));
        }
        let start = backend.handle(Request::Action {
            id: machine.id,
            action: Action::Start,
        });
        assert!(start.err().unwrap().to_string().starts_with(LIBRARY_BUSY));
        assert!(!backend.directory(&machine).exists());
        assert!(store.remove(machine.id).is_err());
        drop(lock);
        backend.store.reload_for_update().unwrap();
        assert_eq!(backend.store.catalog.machines, [machine.clone()]);
        store.remove(machine.id).unwrap();
    }

    /// A duplicated descriptor shares the open file description exactly as a forked,
    /// not yet exec'd child does, so this reproduces that window deterministically.
    #[test]
    fn dropping_the_store_releases_a_lock_shared_with_a_forked_child() {
        let directory = tempfile::tempdir().unwrap();
        let lock_path = directory.path().join("manager.lock");
        let lock = CatalogLock::try_exclusive(&lock_path).unwrap();
        let forked_copy = lock.file.try_clone().unwrap();

        assert!(CatalogLock::try_exclusive(&lock_path).is_err());
        drop(lock);
        assert!(CatalogLock::try_exclusive(&lock_path).is_ok());
        drop(forked_copy);
    }

    #[test]
    fn concurrent_sessions_share_library_and_preserve_each_others_edits() {
        let directory = tempfile::tempdir().unwrap();
        let mut first = Store::open(directory.path()).unwrap();
        let mut second = Store::open(directory.path()).unwrap();
        let vm_a = Machine::new("VM A".into());
        let vm_b = Machine::new("VM B".into());

        first.save(vm_a.clone()).unwrap();
        second.save(vm_b.clone()).unwrap();

        first.reload().unwrap();
        assert_eq!(first.catalog.machines.len(), 2);
        assert!(first.catalog.machines.iter().any(|m| m.id == vm_a.id));
        assert!(first.catalog.machines.iter().any(|m| m.id == vm_b.id));
    }
}
