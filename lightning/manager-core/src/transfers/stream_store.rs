//! Module: lightning.manager_core.transfers.stream_store
//! Purpose: Zero-copy host manifest registry for direct Host -> Guest streaming transfers.
//! Created: 2026-12-26
//! Architecture: Registers local host paths by metadata only (no staging copy, no 8 GiB cap)
//! and streams arbitrary byte ranges directly from source files when Windows reads them via IStream.

use super::clipboard_broker::ClipboardBroker;
use anyhow::{ensure, Context, Result};
use lightning_protocol::wire::{self, LocalTreeEntry, StreamEntry};
use std::{
    collections::{HashMap, VecDeque},
    fs::OpenOptions,
    io::{self, Read, Seek, SeekFrom, Write},
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    sync::{Arc, Mutex},
};

const MAX_ACTIVE_MANIFESTS: usize = 16;

struct HostManifest {
    entries: Vec<LocalTreeEntry>,
}

#[derive(Default)]
struct StoreInner {
    order: VecDeque<String>,
    manifests: HashMap<String, Arc<HostManifest>>,
}

/// Thread-safe registry of host file trees offered to the guest for on-demand streaming.
#[derive(Clone, Default)]
pub struct HostStreamStore {
    inner: Arc<Mutex<StoreInner>>,
}

impl HostStreamStore {
    /// Collect metadata for `paths` without copying any file bytes and return `(id, display_name)`.
    pub fn register(&self, paths: &[PathBuf]) -> Result<(String, String)> {
        let (entries, _) =
            wire::collect_local_tree(paths, wire::MAX_CLIPBOARD_FILES, wire::MAX_FILE_BYTES)?;
        let first_name = entries
            .first()
            .map(|e| {
                e.relative_path
                    .split('/')
                    .next()
                    .unwrap_or(&e.relative_path)
                    .to_owned()
            })
            .context("Empty stream manifest")?;
        let id = uuid::Uuid::new_v4().simple().to_string();
        let manifest = Arc::new(HostManifest { entries });
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| anyhow::anyhow!("Stream store unavailable"))?;
        guard.order.push_back(id.clone());
        guard.manifests.insert(id.clone(), manifest);
        while guard.order.len() > MAX_ACTIVE_MANIFESTS {
            if let Some(oldest) = guard.order.pop_front() {
                guard.manifests.remove(&oldest);
            }
        }
        Ok((id, first_name))
    }

    pub fn get_entries(&self, id: &str) -> Option<Vec<StreamEntry>> {
        let manifest = self.inner.lock().ok()?.manifests.get(id).cloned()?;
        Some(
            manifest
                .entries
                .iter()
                .map(|e| StreamEntry {
                    relative_path: e.relative_path.clone(),
                    is_dir: e.source.is_none(),
                    size: e.size,
                })
                .collect(),
        )
    }

    pub fn resolve_source(&self, id: &str, entry_index: u32) -> Option<PathBuf> {
        let manifest = self.inner.lock().ok()?.manifests.get(id).cloned()?;
        manifest
            .entries
            .get(entry_index as usize)
            .and_then(|e| e.source.clone())
    }

    pub fn remove(&self, id: &str) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.manifests.remove(id);
            guard.order.retain(|item| item != id);
        }
    }

    pub fn serve_manifest(&self, stream: &mut (impl Read + Write)) -> Result<()> {
        let id = wire::text_read(stream)?;
        ensure!(wire::valid_token_id(&id), "Invalid stream identity");
        let entries = self.get_entries(&id).context("Unknown stream manifest")?;
        stream.write_all(&[wire::SUCCESS])?;
        wire::write_stream_manifest(stream, &entries)?;
        Ok(())
    }

    /// Stream `[offset .. offset + length]` (or to EOF when `length == 0`) directly from the host file.
    /// Serves both drag-drop manifests (in `HostStreamStore`) and clipboard file IDs (in `ClipboardBroker`).
    pub fn serve_read(
        &self,
        clipboard: &ClipboardBroker,
        stream: &mut (impl Read + Write),
    ) -> Result<()> {
        let id = wire::text_read(stream)?;
        ensure!(wire::valid_token_id(&id), "Invalid stream identity");
        let entry_index = u32::try_from(wire::u64_read(stream)?)
            .map_err(|_| anyhow::anyhow!("Invalid stream entry index"))?;
        let offset = wire::u64_read(stream)?;
        let requested = wire::u64_read(stream)?;

        let source = self
            .resolve_source(&id, entry_index)
            .or_else(|| clipboard.resolve_source(&id))
            .context("Unknown stream source")?;

        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&source)?;
        let meta = file.metadata()?;
        ensure!(meta.is_file(), "Stream source is not a regular file");
        let file_size = meta.len();
        let remaining = file_size.saturating_sub(offset);
        let to_send = if requested == 0 {
            remaining
        } else {
            remaining.min(requested)
        };
        if to_send > 0 && offset > 0 {
            file.seek(SeekFrom::Start(offset))?;
        }
        stream.write_all(&[wire::SUCCESS])?;
        wire::u64_write(stream, to_send)?;
        if to_send > 0 {
            let copied = io::copy(&mut file.take(to_send), stream)?;
            ensure!(copied == to_send, "Stream source truncated during read");
        }
        stream.flush()?;
        Ok(())
    }

    pub fn serve_done(&self, stream: &mut (impl Read + Write)) -> Result<()> {
        let id = wire::text_read(stream)?;
        ensure!(wire::valid_token_id(&id), "Invalid stream identity");
        self.remove(&id);
        stream.write_all(&[wire::SUCCESS])?;
        Ok(())
    }

    /// Legacy `GET_TREE` fallback so older tests/clients can still pull a registered manifest.
    pub fn serve_get_tree(&self, id: &str, stream: &mut impl Write) -> Result<bool> {
        let Some(manifest) = self.inner.lock().ok().and_then(|g| g.manifests.get(id).cloned())
        else {
            return Ok(false);
        };
        stream.write_all(&[wire::SUCCESS])?;
        wire::write_collected_tree(stream, &manifest.entries, wire::MAX_FILE_BYTES)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn host_stream_store_serves_manifest_and_arbitrary_ranges_without_copying() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("VideoProject");
        std::fs::create_dir_all(folder.join("Clips")).unwrap();
        std::fs::write(folder.join("Clips/take1.bin"), b"0123456789abcdef").unwrap();

        let store = HostStreamStore::default();
        let (id, name) = store.register(&[folder]).unwrap();
        assert_eq!(name, "VideoProject");

        let entries = store.get_entries(&id).unwrap();
        assert_eq!(entries.len(), 3);
        assert!(entries[0].is_dir);
        assert!(entries[1].is_dir);
        assert_eq!(entries[2].relative_path, "VideoProject/Clips/take1.bin");
        assert_eq!(entries[2].size, 16);

        // Request slice [4..10] -> "456789"
        let clipboard = ClipboardBroker::default();
        let mut req = Vec::new();
        wire::text_write(&mut req, &id).unwrap();
        wire::u64_write(&mut req, 2).unwrap();
        wire::u64_write(&mut req, 4).unwrap();
        wire::u64_write(&mut req, 6).unwrap();

        struct Duplex {
            input: Cursor<Vec<u8>>,
            output: Vec<u8>,
        }
        impl Read for Duplex {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.input.read(buf)
            }
        }
        impl Write for Duplex {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.output.extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let mut duplex = Duplex {
            input: Cursor::new(req),
            output: Vec::new(),
        };
        store.serve_read(&clipboard, &mut duplex).unwrap();
        let mut resp = Cursor::new(duplex.output);
        wire::check_status(&mut resp).unwrap();
        assert_eq!(wire::u64_read(&mut resp).unwrap(), 6);
        let mut payload = [0u8; 6];
        resp.read_exact(&mut payload).unwrap();
        assert_eq!(&payload, b"456789");

        store.remove(&id);
        assert!(store.get_entries(&id).is_none());
    }
}
