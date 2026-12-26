//! Module: lightning.manager.transfers.inbox
//! Purpose: Manage VM transfer quotas, atomic staging directories, and file/tree operations.
//! Created: 2026-12-24
//! Architecture: Pure-Rust filesystem service with zero network, QMP, or GUI dependencies.

use anyhow::{ensure, Context, Result};
use lightning_protocol::wire;
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

// Keep the aggregate storage budget independent of the per-file protocol bound.
pub const MAX_INBOX_BYTES: u64 = 8 * 1024 * 1024 * 1024;

#[derive(Clone)]
pub struct Inbox {
    root: PathBuf,
}

impl Inbox {
    pub fn open(root: PathBuf) -> Result<Self> {
        let inbox = Self::queue_only(root)?;
        fs::create_dir_all(inbox.clipboard_dir())?;
        wire::prune_batches(&inbox.clipboard_dir(), 2);
        Ok(inbox)
    }

    pub(crate) fn queue_only(root: PathBuf) -> Result<Self> {
        fs::create_dir_all(root.join("pending"))?;
        fs::create_dir_all(root.join("received"))?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path { &self.root }
    pub fn pending_dir(&self) -> PathBuf { self.root.join("pending") }
    pub fn received_dir(&self) -> PathBuf { self.root.join("received") }
    pub fn clipboard_dir(&self) -> PathBuf { self.root.join("clipboard") }

    pub fn queue_file(&self, path: &Path) -> Result<String> {
        ensure!(path.is_file(), "Only regular files can be transferred; archive a folder first.");
        let name = path.file_name().and_then(|n| n.to_str()).context("Filename must be UTF-8")?;
        wire::filename(name)?;
        let size = fs::metadata(path)?.len();
        ensure!(size <= wire::MAX_FILE_BYTES, "File exceeds the 8 GiB transfer limit");
        let pending = self.pending_dir();
        ensure!(fs::read_dir(&pending)?.count() < wire::MAX_QUEUE_FILES as usize, "Transfer queue is full");
        ensure_capacity(&pending, size)?;
        // Keep publication within one parent for filesystems without directory moves.
        let staging = tempfile::tempdir_in(&pending)?;
        let mut source = File::open(path)?;
        let actual_size = source.metadata()?.len();
        let mut target = File::create(staging.path().join(name))?;
        wire::receive_file(&mut source, &mut target, actual_size)?;
        target.sync_all()?;
        drop(target);
        let id = uuid::Uuid::new_v4().simple().to_string();
        fs::rename(staging.path(), pending.join(&id))?;
        Ok(id)
    }

    pub fn queue_tree_item(&self, path: &Path) -> Result<(String, String)> {
        let (entries, total_bytes) = wire::collect_local_tree(
            std::slice::from_ref(&path.to_path_buf()),
            wire::MAX_CLIPBOARD_FILES,
            wire::MAX_FILE_BYTES,
        )?;
        let pending = self.pending_dir();
        ensure_capacity(&pending, total_bytes)?;
        let staging = tempfile::tempdir_in(&pending)?;
        let mut top_names = wire::copy_collected_tree(&entries, staging.path(), wire::MAX_FILE_BYTES)?;
        ensure!(top_names.len() == 1, "Expected single drop root entry");
        let name = top_names.pop().unwrap();
        let id = uuid::Uuid::new_v4().simple().to_string();
        fs::rename(staging.path(), pending.join(&id))?;
        Ok((id, name))
    }

    pub fn list_received(&self) -> Result<Vec<PathBuf>> {
        let mut received = Vec::new();
        for directory in published_directories(&self.received_dir())? {
            for entry in fs::read_dir(directory)? {
                let entry = entry?;
                let kind = entry.file_type()?;
                if kind.is_file() || kind.is_dir() {
                    received.push(entry.path());
                }
            }
        }
        received.sort();
        Ok(received)
    }

    pub fn pending_count(&self) -> Result<usize> {
        Ok(published_directories(&self.pending_dir())?.len())
    }

    pub fn receive_batch_into_received(&self, stream: &mut impl Read) -> Result<Vec<PathBuf>> {
        let received = self.received_dir();
        let (existing_bytes, existing_batches) = directory_usage(&received)?;
        check_inbox_budget(existing_bytes, existing_batches, 0)?;
        let count = wire::u64_read(stream)?;
        ensure!(count > 0 && count <= wire::MAX_QUEUE_FILES, "Invalid drag file count");
        let staging = tempfile::tempdir_in(&received)?;
        let mut names = Vec::new();
        let mut incoming_bytes = 0u64;
        for _ in 0..count {
            let name = wire::text_read(stream)?;
            wire::filename(&name)?;
            ensure!(!names.contains(&name), "Duplicate drag filename");
            let size = wire::u64_read(stream)?;
            incoming_bytes = incoming_bytes.saturating_add(size);
            check_inbox_budget(existing_bytes, existing_batches, incoming_bytes)?;
            let mut file = File::create(staging.path().join(&name))?;
            wire::receive_file(stream, &mut file, size)?;
            file.sync_all()?;
            names.push(name);
        }
        let destination = received.join(uuid::Uuid::new_v4().simple().to_string());
        fs::rename(staging.path(), &destination)?;
        Ok(names.into_iter().map(|name| destination.join(name)).collect())
    }

    pub fn receive_tree_into_received(&self, stream: &mut impl Read) -> Result<Vec<PathBuf>> {
        let received = self.received_dir();
        let (existing_bytes, existing_batches) = directory_usage(&received)?;
        check_inbox_budget(existing_bytes, existing_batches, 0)?;
        let staging = tempfile::tempdir_in(&received)?;
        let top_names = wire::read_tree(
            stream,
            staging.path(),
            wire::MAX_CLIPBOARD_FILES,
            MAX_INBOX_BYTES,
            |incoming| {
                check_inbox_budget(existing_bytes, existing_batches, incoming)
                    .map_err(|e| wire::fail(&e.to_string()))
            },
        )?;
        let destination = received.join(uuid::Uuid::new_v4().simple().to_string());
        fs::rename(staging.path(), &destination)?;
        Ok(top_names.into_iter().map(|name| destination.join(name)).collect())
    }

    pub fn stage_clipboard_tree(&self, stream: &mut impl Read) -> Result<(PathBuf, Vec<PathBuf>)> {
        let clipboard_dir = self.clipboard_dir();
        fs::create_dir_all(&clipboard_dir)?;
        let staging = tempfile::tempdir_in(&clipboard_dir)?;
        let top_names = wire::read_tree(
            stream,
            staging.path(),
            wire::MAX_CLIPBOARD_FILES,
            wire::MAX_CLIPBOARD_TOTAL_BYTES,
            |_| Ok(()),
        )?;
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let batch_dir = clipboard_dir.join(format!("{stamp:020}-{}", uuid::Uuid::new_v4().simple()));
        fs::rename(staging.path(), &batch_dir)?;
        let staged_paths = top_names.into_iter().map(|name| batch_dir.join(name)).collect();
        Ok((batch_dir, staged_paths))
    }

    pub fn serve_list(&self, stream: &mut impl Write) -> Result<()> {
        let mut pending = Vec::new();
        for directory in published_directories(&self.pending_dir())? {
            for file in fs::read_dir(&directory)? {
                let file = file?;
                if file.file_type()?.is_file() {
                    pending.push((
                        directory.file_name().unwrap().to_string_lossy().into_owned(),
                        file.file_name().to_string_lossy().into_owned(),
                        file.metadata()?.len(),
                    ));
                }
            }
        }
        stream.write_all(&[wire::SUCCESS])?;
        wire::u64_write(stream, pending.len() as u64)?;
        for (id, name, size) in pending {
            wire::text_write(stream, &id)?;
            wire::text_write(stream, &name)?;
            wire::u64_write(stream, size)?;
        }
        Ok(())
    }

    /// Only queued snapshots are resumable. The sender owns the snapshot
    /// until ACK, so reconnects always address the same sorted tree.
    pub fn serve_range(&self, stream: &mut (impl Read + Write)) -> Result<()> {
        stream.write_all(&[wire::SUCCESS])?;
        let id = wire::text_read(stream)?;
        ensure!(valid_transfer_id(&id), "Invalid transfer identity");
        let offset = wire::u64_read(stream)?;
        let directory = self.pending_dir().join(id);
        let mut roots = fs::read_dir(&directory)?
            .map(|item| item.map(|entry| entry.path()))
            .collect::<std::io::Result<Vec<_>>>()?;
        roots.sort();
        let (entries, total) = wire::collect_local_tree(
            &roots, wire::MAX_CLIPBOARD_FILES, wire::MAX_FILE_BYTES,
        )?;
        stream.write_all(&[wire::SUCCESS])?;
        wire::u64_write(stream, total)?;
        let mut writer = std::io::BufWriter::with_capacity(wire::COPY_BUFFER_BYTES, &mut *stream);
        let progress = wire::write_tree_from(&mut writer, &entries, wire::MAX_FILE_BYTES, offset)?;
        writer.flush()?;
        drop(writer);
        progress.phase("Finishing in Windows");
        // This status covers publication, not merely writing the last TCP packet.
        let mut result = [0];
        stream.read_exact(&mut result)?;
        if result[0] == wire::SUCCESS {
            lightning_protocol::progress::clear_wait();
        } else {
            lightning_protocol::progress::notice("Windows could not place the files");
        }
        Ok(())
    }

    pub fn serve_get_tree(&self, stream: &mut (impl Read + Write)) -> Result<()> {
        let id = wire::text_read(stream)?;
        ensure!(valid_transfer_id(&id), "Invalid transfer identity");
        let directory = self.pending_dir().join(id);
        let mut roots = Vec::new();
        for entry in fs::read_dir(&directory).context("Missing queued transfer")? {
            roots.push(entry?.path());
        }
        let (entries, _) = wire::collect_local_tree(&roots, wire::MAX_CLIPBOARD_FILES, wire::MAX_FILE_BYTES)?;
        stream.write_all(&[wire::SUCCESS])?;
        wire::write_collected_tree(stream, &entries, wire::MAX_FILE_BYTES)?;
        Ok(())
    }

    pub fn serve_get(&self, stream: &mut (impl Read + Write)) -> Result<()> {
        let id = wire::text_read(stream)?;
        ensure!(valid_transfer_id(&id), "Invalid transfer identity");
        let mut entries = fs::read_dir(self.pending_dir().join(id))?;
        let path = entries.next().context("Missing queued file")??.path();
        let mut file = File::open(path)?;
        let size = file.metadata()?.len();
        ensure!(size <= wire::MAX_FILE_BYTES, "File too large");
        stream.write_all(&[wire::SUCCESS])?;
        wire::u64_write(stream, size)?;
        wire::receive_file(&mut file, stream, size)?;
        Ok(())
    }

    pub fn serve_ack(&self, stream: &mut (impl Read + Write)) -> Result<()> {
        let id = wire::text_read(stream)?;
        ensure!(valid_transfer_id(&id), "Invalid transfer identity");
        let directory = self.pending_dir().join(id);
        if directory.exists() {
            fs::remove_dir_all(directory)?;
        }
        stream.write_all(&[wire::SUCCESS])?;
        Ok(())
    }

    pub fn serve_put(&self, stream: &mut (impl Read + Write)) -> Result<()> {
        let name = wire::text_read(stream)?;
        wire::filename(&name)?;
        let size = wire::u64_read(stream)?;
        ensure!(size <= wire::MAX_FILE_BYTES, "File too large");
        let received = self.received_dir();
        ensure_capacity(&received, size)?;
        let staging = tempfile::tempdir_in(&received)?;
        let mut file = File::create(staging.path().join(name))?;
        wire::receive_file(stream, &mut file, size)?;
        file.sync_all()?;
        drop(file);
        fs::rename(staging.path(), received.join(uuid::Uuid::new_v4().simple().to_string()))?;
        stream.write_all(&[wire::SUCCESS])?;
        Ok(())
    }
}

pub fn valid_transfer_id(name: &str) -> bool {
    wire::valid_token_id(name)
}

/// Incomplete sibling staging directories must never appear in UI or wire listings.
pub fn published_directories(root: &Path) -> Result<Vec<PathBuf>> {
    let mut directories = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() && entry.file_name().to_str().is_some_and(valid_transfer_id)
        {
            directories.push(entry.path());
        }
    }
    Ok(directories)
}

fn subtree_bytes(path: &Path) -> Result<u64> {
    let meta = fs::symlink_metadata(path)?;
    let kind = meta.file_type();
    if kind.is_symlink() {
        return Ok(0);
    }
    if kind.is_file() {
        return Ok(meta.len());
    }
    if kind.is_dir() {
        let mut sum = 0u64;
        for child in fs::read_dir(path)? {
            sum = sum.saturating_add(subtree_bytes(&child?.path())?);
        }
        return Ok(sum);
    }
    Ok(0)
}

pub fn directory_usage(directory: &Path) -> Result<(u64, usize)> {
    let batches = published_directories(directory)?;
    let mut bytes = 0u64;
    for batch in &batches {
        bytes = bytes.saturating_add(subtree_bytes(batch)?);
    }
    Ok((bytes, batches.len()))
}

pub fn check_inbox_budget(existing_bytes: u64, existing_batches: usize, incoming: u64) -> Result<()> {
    ensure!(
        existing_bytes.saturating_add(incoming) <= MAX_INBOX_BYTES
            && existing_batches < wire::MAX_QUEUE_FILES as usize,
        "Transfer inbox is full. Move received files out or wait for queued files to finish."
    );
    Ok(())
}

pub fn ensure_capacity(directory: &Path, incoming: u64) -> Result<()> {
    let (bytes, batches) = directory_usage(directory)?;
    check_inbox_budget(bytes, batches, incoming)
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn quota_budget_and_atomic_staging_enforce_limits() {
        assert!(check_inbox_budget(0, 0, MAX_INBOX_BYTES).is_ok());
        assert!(check_inbox_budget(MAX_INBOX_BYTES, 0, 1).is_err());
        assert!(check_inbox_budget(0, wire::MAX_QUEUE_FILES as usize, 0).is_err());

        let dir = tempfile::tempdir().unwrap();
        let inbox = Inbox::open(dir.path().join("bridge")).unwrap();
        let staging = tempfile::tempdir_in(inbox.pending_dir()).unwrap();
        fs::write(staging.path().join("tmp.bin"), b"ignored").unwrap();
        assert_eq!(directory_usage(&inbox.pending_dir()).unwrap(), (0, 0));

        let folder = dir.path().join("Nested/Sub");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("a.bin"), b"12345").unwrap();
        let (id, name) = inbox.queue_tree_item(&dir.path().join("Nested")).unwrap();
        assert!(valid_transfer_id(&id));
        assert_eq!(name, "Nested");
        assert_eq!(directory_usage(&inbox.pending_dir()).unwrap(), (5, 1));
    }
}
