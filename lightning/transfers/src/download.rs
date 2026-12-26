//! Stage a host clipboard selection on the worker, before opening the Windows clipboard.
use super::{wire, Client};
use lightning_protocol::progress::CopyProgress;
use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::{self, BufReader, Read, Write},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Default)]
pub(super) struct Attempts {
    version: wire::ClipboardVersion,
    count: u8,
}

impl Attempts {
    pub(super) fn allow(&mut self, version: &wire::ClipboardVersion) -> bool {
        if self.version != *version {
            self.version = version.clone();
            self.count = 0;
        }
        self.count = self.count.saturating_add(1);
        self.count <= 2
    }
}

pub(super) fn stage(
    client: &Client,
    version: &wire::ClipboardVersion,
    entries: &[wire::ClipboardFile],
    current: impl Fn() -> bool,
) -> io::Result<Vec<PathBuf>> {
    if entries.is_empty() {
        return Ok(Vec::new());
    }
    let root = client.downloads.join("Clipboard");
    fs::create_dir_all(&root)?;
    wire::prune_batches(&root, 2);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let batch = root.join(stamp.to_string());
    fs::create_dir(&batch)?;
    let result = (|| {
        let total = entries.iter().map(|item| item.size).sum();
        let progress = CopyProgress::start(Some(total), entries.len());
        let mut stream = None;
        if let Some(first) = entries.iter().find(|item| !item.is_dir) {
            let mut socket = client.connect(wire::CLIPBOARD_GET_BATCH)?;
            let mut response = [0];
            socket.read_exact(&mut response)?;
            match response[0] {
                wire::SUCCESS => {
                    version.write(&mut socket)?;
                    wire::text_write(&mut socket, &first.id)?;
                    stream = Some(BufReader::with_capacity(wire::COPY_BUFFER_BYTES, socket));
                }
                // Older managers explicitly reject unknown operations.
                wire::FAILURE => (),
                _ => return Err(wire::fail("Unknown clipboard batch response")),
            }
        }

        let mut roots = HashSet::new();
        let mut paths = Vec::new();
        for entry in entries {
            if !current() {
                return Err(wire::fail("Clipboard changed while receiving files"));
            }
            wire::relative_path(&entry.relative_path)?;
            let name = entry.relative_path.split('/').next().unwrap();
            if roots.insert(name.to_ascii_lowercase()) {
                paths.push(batch.join(name));
            }
            let target = batch.join(&entry.relative_path);
            if entry.is_dir {
                fs::create_dir_all(&target)?;
                progress.finish_item();
                continue;
            }
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut single;
            let reader = match stream.as_mut() {
                Some(batch) => batch,
                None => {
                    let mut socket = client.connect(wire::CLIPBOARD_GET_FILE)?;
                    wire::text_write(&mut socket, &entry.id)?;
                    wire::check_status(&mut socket)?;
                    single = BufReader::new(socket);
                    &mut single
                }
            };
            if wire::u64_read(reader)? != entry.size {
                return Err(wire::fail("Clipboard file changed after copy"));
            }
            let mut file = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(target)?;
            progress.copy(reader, &mut file, entry.size)?;
            // This temporary cache only needs to be readable by Explorer.
            // A disk barrier per file can stall the entire virtual disk.
            file.flush()?;
        }
        if let Some(mut stream) = stream {
            wire::check_status(&mut stream)?;
        }
        Ok(paths)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(batch);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::TcpListener, thread};

    #[test]
    fn failed_batches_stop_retrying_until_a_new_revision() {
        let mut attempts = Attempts::default();
        let mut version = wire::ClipboardVersion::default();
        assert!(attempts.allow(&version));
        assert!(attempts.allow(&version));
        assert!(!attempts.allow(&version));
        version.revision += 1;
        assert!(attempts.allow(&version));
    }

    #[test]
    fn batch_or_legacy_stages_only_complete_files() {
        for (legacy, truncated) in [(false, false), (false, true), (true, false)] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let downloads = std::env::temp_dir().join(format!(
                "ql-batch-{}-{legacy}-{truncated}",
                std::process::id()
            ));
            fs::create_dir(&downloads).unwrap();
            let client = Client {
                address: listener.local_addr().unwrap().to_string(),
                token: "a".repeat(32),
                downloads: downloads.clone(),
                receive_lock: Default::default(),
            };
            let entry = wire::ClipboardFile {
                id: "b".repeat(32),
                relative_path: "folder/test".into(),
                is_dir: false,
                size: 4,
            };
            let version = wire::ClipboardVersion::default();
            let server = thread::spawn(move || {
                let accept = |op| {
                    let mut socket = listener.accept().unwrap().0;
                    let mut header = [0; 37];
                    socket.read_exact(&mut header).unwrap();
                    assert_eq!(header[36], op);
                    socket
                };
                let mut socket = accept(wire::CLIPBOARD_GET_BATCH);
                if legacy {
                    socket.write_all(&[wire::FAILURE]).unwrap();
                    socket = accept(wire::CLIPBOARD_GET_FILE);
                } else {
                    socket.write_all(&[wire::SUCCESS]).unwrap();
                    wire::ClipboardVersion::read(&mut socket).unwrap();
                }
                assert_eq!(wire::text_read(&mut socket).unwrap(), "b".repeat(32));
                if legacy {
                    socket.write_all(&[wire::SUCCESS]).unwrap();
                }
                wire::u64_write(&mut socket, 4).unwrap();
                if truncated {
                    socket.write_all(b"abc").unwrap();
                } else {
                    socket.write_all(b"abcd").unwrap();
                    if !legacy {
                        socket.write_all(&[wire::SUCCESS]).unwrap();
                    }
                }
            });
            let result = stage(&client, &version, &[entry], || true);
            server.join().unwrap();
            if truncated {
                assert!(result.is_err());
                assert_eq!(
                    fs::read_dir(downloads.join("Clipboard")).unwrap().count(),
                    0
                );
            } else {
                assert_eq!(fs::read(result.unwrap()[0].join("test")).unwrap(), b"abcd");
            }
            fs::remove_dir_all(downloads).unwrap();
        }
    }

    #[test]
    #[ignore = "Run with the manager-core Wine integration fixture"]
    fn receive_fixture() {
        let client = super::super::configured_client(
            std::path::Path::new("fixture.conf"),
            PathBuf::from("guest"),
        )
        .unwrap();
        let mut socket = client.connect(wire::CLIPBOARD_SYNC_FILES).unwrap();
        wire::ClipboardVersion::default()
            .write(&mut socket)
            .unwrap();
        wire::clipboard_bundle_write(&mut socket, None).unwrap();
        wire::check_status(&mut socket).unwrap();
        let reply = wire::ClipboardBundleReply::read(&mut socket).unwrap();
        let manifest = reply.bundle.unwrap().files;
        assert_eq!(manifest.len(), 1027);
        let paths = stage(&client, &reply.version, &manifest, || true).unwrap();
        assert_eq!(paths.len(), 1);
        assert!(paths[0].join("empty").is_dir());
        for n in 0..1024u32 {
            assert_eq!(
                fs::read(paths[0].join(n.to_string())).unwrap(),
                n.to_le_bytes()
            );
        }
        assert_eq!(
            fs::read(paths[0].join("large")).unwrap(),
            vec![42; 32 * 1024 * 1024]
        );
    }
}
