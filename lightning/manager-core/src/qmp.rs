//! Module: lightning.manager.qmp
//! Purpose: Negotiate QMP and match replies while tolerating asynchronous events.
//! Created: 2026-10-08
//! Architecture: Bounded Unix-socket I/O; backend decides which commands to issue.
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, OnceLock},
    time::{Duration, Instant},
};

const IO_TIMEOUT: Duration = Duration::from_secs(5);
const DISK_FLUSH_TIMEOUT: Duration = Duration::from_secs(120);
// A 1 MiB HTML selection and its plain fallback may expand under JSON escaping.
const MAX_MESSAGE_BYTES: u64 = 8 * 1024 * 1024;

/// Serialize concurrent in-process callers on QEMU's single-client QMP Unix socket so
/// background transfer/clipboard polls never starve lifecycle actions like PowerOff.
struct SocketLease(Arc<(Mutex<bool>, Condvar)>);

impl SocketLease {
    fn acquire(path: &Path, timeout: Duration) -> Result<Self> {
        static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<(Mutex<bool>, Condvar)>>>> =
            OnceLock::new();
        let entry = {
            let mut map = LOCKS
                .get_or_init(Default::default)
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            map.entry(path.to_path_buf())
                .or_insert_with(|| Arc::new((Mutex::new(false), Condvar::new())))
                .clone()
        };
        let (lock, ready) = &*entry;
        let busy = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (mut busy, _) = ready
            .wait_timeout_while(busy, timeout, |held| *held)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        ensure!(!*busy, "Timed out waiting for another QMP operation");
        *busy = true;
        drop(busy);
        Ok(Self(entry))
    }
}

impl Drop for SocketLease {
    fn drop(&mut self) {
        let (lock, ready) = &*self.0;
        let mut busy = lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *busy = false;
        ready.notify_one();
    }
}

pub struct Qmp {
    stream: BufReader<UnixStream>,
    sequence: u64,
    _lease: SocketLease,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::thread;

    #[test]
    fn waiting_for_a_busy_vm_is_bounded_and_does_not_steal_its_lease() {
        let path = Path::new("busy-test-qmp");
        let held = SocketLease::acquire(path, Duration::ZERO).unwrap();
        assert!(SocketLease::acquire(path, Duration::from_millis(2)).is_err());
        assert!(SocketLease::acquire(path, Duration::ZERO).is_err());
        assert!(SocketLease::acquire(Path::new("other-qmp"), Duration::ZERO).is_ok());
        drop(held);
        assert!(SocketLease::acquire(path, Duration::ZERO).is_ok());
    }

    /// A disk flush error must stop the shutdown sequence before quit is sent.
    #[test]
    fn forced_poweroff_requires_successful_flush() {
        for fail_flush in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join("qmp");
            let listener = UnixListener::bind(&path).unwrap();
            let server = thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                let mut stream = BufReader::new(stream);
                writeln!(stream.get_mut(), "{}", json!({"QMP":{}})).unwrap();
                let mut commands = Vec::new();

                loop {
                    let mut line = String::new();

                    if stream.read_line(&mut line).unwrap() == 0 {
                        break;
                    }
                    let request: Value = serde_json::from_str(&line).unwrap();
                    let command = request["execute"].as_str().unwrap().to_owned();
                    commands.push(command.clone());
                    let response = if command == "stop" && fail_flush {
                        json!({"id":request["id"],"error":{"class":"GenericError","desc":"disk flush failed"}})
                    } else {
                        json!({"id":request["id"],"return":{}})
                    };
                    writeln!(stream.get_mut(), "{response}").unwrap();
                }
                commands
            });
            let mut qmp = Qmp::connect(&path).unwrap();
            assert_eq!(qmp.power_off().is_err(), fail_flush);
            drop(qmp);
            let commands = server.join().unwrap();

            if fail_flush {
                assert_eq!(commands, ["qmp_capabilities", "stop"]);
            } else {
                assert_eq!(commands, ["qmp_capabilities", "stop", "quit"]);
            }
        }
    }

    /// Background QMP polls must release the single-client QMP socket immediately so
    /// lifecycle operations (query-status, stop, quit) never deadlock waiting for a peer.
    #[test]
    fn qmp_pool_releases_socket_for_subsequent_lifecycle_calls() {
        use crate::transfers::{server::QmpPool, QmpExecutor};

        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("qmp");
        let listener = UnixListener::bind(&path).unwrap();
        let server = thread::spawn(move || {
            for _ in 0..2 {
                let (stream, _) = listener.accept().unwrap();
                let mut stream = BufReader::new(stream);
                writeln!(stream.get_mut(), "{}", json!({"QMP":{}})).unwrap();
                loop {
                    let mut line = String::new();
                    if stream.read_line(&mut line).unwrap() == 0 {
                        break;
                    }
                    let request: Value = serde_json::from_str(&line).unwrap();
                    let response = json!({"id": request["id"], "return": {"status": "running"}});
                    writeln!(stream.get_mut(), "{response}").unwrap();
                }
            }
        });
        let pool = QmpPool::default();
        let _ = pool.execute(&path, "query-status", json!({})).unwrap();
        // Second client connects immediately because QmpPool did not hold the socket open.
        let mut qmp = Qmp::connect(&path).unwrap();
        assert_eq!(
            qmp.execute("query-status", json!({})).unwrap()["status"],
            "running"
        );
        drop(qmp);
        server.join().unwrap();
    }
}

impl Qmp {
    /// Use an existing installer drive when possible. Older running guests may
    /// have no drive for a package that has never been attached.
    pub fn set_installer_media(&mut self, cd: &str, iso: Option<&Path>) -> Result<()> {
        let blocks = self.execute("query-block", json!({}))?;
        let blocks = blocks.as_array().context("Invalid QEMU block device list")?;
        let drive = blocks.iter().find(|block| block["qdev"].as_str() == Some(cd));

        let Some(iso) = iso else {
            if drive.is_some_and(|block| block.get("inserted").is_some()) {
                self.execute("blockdev-open-tray", json!({ "id": cd }))?;
                self.execute("blockdev-remove-medium", json!({ "id": cd }))
                    .context("Close the guest installer or eject its CD in the guest and retry")?;
                self.execute("blockdev-close-tray", json!({ "id": cd }))?;
            }
            return Ok(());
        };
        let path = iso.to_str().context("The installer ISO path must be UTF-8")?;
        let medium = json!({
            "id": cd,
            "filename": path,
            "format": "raw",
            "read-only-mode": "read-only",
        });
        if drive.is_some() {
            self.execute("blockdev-change-medium", medium)
                .context("Could not change the installer CD. If the guest is using it, close the installer or eject the CD and retry")?;
            return Ok(());
        }

        let usb = format!("{cd}-usb");
        self.execute(
            "device_add",
            json!({ "driver": "usb-bot", "id": usb, "bus": "usb.0" }),
        )?;
        // usb-bot stays invisible to the guest until its optical drive is ready.
        let result = (|| -> Result<()> {
            self.execute(
                "device_add",
                json!({ "driver": "scsi-cd", "id": cd, "bus": format!("{usb}.0"), "lun": 0 }),
            )?;
            self.execute("blockdev-change-medium", medium)?;
            self.execute(
                "qom-set",
                json!({ "path": format!("/machine/peripheral/{usb}"),
                    "property": "attached", "value": true }),
            )?;
            Ok(())
        })();
        if result.is_err() {
            let _ = self.execute("device_del", json!({ "id": usb }));
        }
        result
    }

    /// Pause guest writes, drain outstanding I/O and check the disk flush before
    /// requesting process exit. A failed flush leaves the paused VM available.
    pub fn power_off(&mut self) -> Result<()> {
        self.stream
            .get_ref()
            .set_read_timeout(Some(DISK_FLUSH_TIMEOUT))?;
        self.stream
            .get_ref()
            .set_write_timeout(Some(DISK_FLUSH_TIMEOUT))?;
        let result = self
            .execute_with_timeout("stop", json!({}), DISK_FLUSH_TIMEOUT)
            .and_then(|_| self.execute_with_timeout("quit", json!({}), DISK_FLUSH_TIMEOUT))
            .map(|_| ());
        self.stream.get_ref().set_read_timeout(Some(IO_TIMEOUT))?;
        self.stream.get_ref().set_write_timeout(Some(IO_TIMEOUT))?;
        result
    }
    pub fn connect(path: &Path) -> Result<Self> {
        let lease = SocketLease::acquire(path, IO_TIMEOUT)?;
        let stream =
            crate::control_socket::connect(path, IO_TIMEOUT)
                .context("Could not connect to the VM control socket")?;
        let mut qmp = Self {
            stream: BufReader::new(stream),
            sequence: 0,
            _lease: lease,
        };
        ensure!(qmp.read()?.get("QMP").is_some(), "Invalid QMP greeting");
        qmp.execute("qmp_capabilities", json!({}))?;
        Ok(qmp)
    }

    fn read(&mut self) -> Result<Value> {
        let mut line = String::new();
        let size = self
            .stream
            .by_ref()
            .take(MAX_MESSAGE_BYTES)
            .read_line(&mut line)?;
        ensure!(
            size > 0 && line.ends_with('\n'),
            "QMP disconnected or exceeded the message limit"
        );
        Ok(serde_json::from_str(&line)?)
    }

    pub fn execute(&mut self, command: &str, arguments: Value) -> Result<Value> {
        self.execute_with_timeout(command, arguments, IO_TIMEOUT)
    }

    fn execute_with_timeout(
        &mut self,
        command: &str,
        arguments: Value,
        timeout: Duration,
    ) -> Result<Value> {
        self.sequence += 1;
        let id = self.sequence;
        writeln!(
            self.stream.get_mut(),
            "{}",
            json!({"execute":command,"arguments":arguments,"id":id})
        )?;
        let start = Instant::now();

        while start.elapsed() < timeout {
            let response = self.read()?;

            if response["id"].as_u64() != Some(id) {
                continue;
            }
            if let Some(error) = response.get("error") {
                bail!("QEMU: {}", error["desc"]);
            }
            return response
                .get("return")
                .cloned()
                .context("QMP reply has no result");
        }
        bail!("QMP command timed out")
    }
}
