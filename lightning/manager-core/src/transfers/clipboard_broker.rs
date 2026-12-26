//! Module: lightning.manager.transfers.clipboard_broker
//! Purpose: Coordinate host <-> guest clipboard text, HTML, photo, and file-tree sync.
//! Created: 2026-12-24
//! Architecture: 100% pure Rust backed directly by HostClipboard (Wayland DataControl) and
//! PhotoDecoder; zero QEMU QMP calls and zero BQL contention.

use super::{inbox::Inbox, PhotoDecoder};
use crate::clipboard::{
    ClipboardContent, HostClipboard, HostClipboardSnapshot, InMemoryClipboard, PublishOutcome,
};
use anyhow::{ensure, Context, Result};
use lightning_protocol::wire;
use std::{
    collections::{HashMap, HashSet},
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

#[derive(Default)]
struct ClipboardFiles {
    epoch: String,
    revision: u64,
    entries: Vec<wire::ClipboardFile>,
    sources: HashMap<String, PathBuf>,
}

pub struct ClipboardBroker {
    enabled: AtomicBool,
    backend: Arc<dyn HostClipboard>,
    files: Mutex<ClipboardFiles>,
}

impl Default for ClipboardBroker {
    fn default() -> Self {
        Self::new(Arc::new(InMemoryClipboard::new()))
    }
}

impl ClipboardBroker {
    pub fn new(backend: Arc<dyn HostClipboard>) -> Self {
        Self {
            enabled: AtomicBool::new(false),
            backend,
            files: Mutex::new(ClipboardFiles::default()),
        }
    }

    pub fn set_enabled(&self, enabled: bool) -> bool {
        self.enabled.swap(enabled, Ordering::AcqRel) != enabled
    }

    fn ensure_enabled(&self) -> Result<()> {
        ensure!(
            self.enabled.load(Ordering::Acquire),
            "Clipboard sharing is disabled"
        );
        Ok(())
    }

    pub fn serve_get_file(&self, stream: &mut (impl Read + Write)) -> Result<()> {
        self.ensure_enabled()?;
        let id = wire::text_read(stream)?;
        ensure!(wire::valid_token_id(&id), "Invalid clipboard file identity");
        let source = self
            .files
            .lock()
            .map_err(|_| anyhow::anyhow!("Clipboard files unavailable"))?
            .sources
            .get(&id)
            .cloned()
            .context("Unknown clipboard file identity")?;
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&source)?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.len() <= wire::MAX_CLIPBOARD_TOTAL_BYTES,
            "Clipboard source file is no longer valid"
        );
        let size = meta.len();
        stream.write_all(&[wire::SUCCESS])?;
        wire::u64_write(stream, size)?;
        wire::receive_file(&mut file, stream, size)?;
        Ok(())
    }

    /// Send exactly the published manifest in order, without holding the cache
    /// mutex during disk or network I/O. Old guests can still fetch one file.
    pub fn serve_batch(&self, stream: &mut (impl Read + Write)) -> Result<()> {
        self.ensure_enabled()?;
        stream.write_all(&[wire::SUCCESS])?;
        let version = wire::ClipboardVersion::read(stream)?;
        let first = wire::text_read(stream)?;
        let items = {
            let cache = self.files.lock().map_err(|_| anyhow::anyhow!("Clipboard unavailable"))?;
            ensure!(cache.epoch == version.epoch && cache.revision == version.revision,
                    "Clipboard changed");
            let mut items = Vec::new();
            for item in cache.entries.iter().filter(|item| !item.is_dir) {
                if items.is_empty() {
                    ensure!(item.id == first, "Clipboard selection changed");
                }
                items.push((cache.sources.get(&item.id).context("Missing source")?.clone(), item.size));
            }
            ensure!(!items.is_empty(), "Empty batch");
            items
        };
        let progress = lightning_protocol::progress::CopyProgress::start(
            Some(items.iter().map(|(_, size)| size).sum()), items.len(),
        );
        let mut writer = std::io::BufWriter::with_capacity(wire::COPY_BUFFER_BYTES, stream);
        for (source, size) in items {
            self.ensure_enabled()?;
            let mut file = OpenOptions::new().read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(source)?;
            let meta = file.metadata()?;
            ensure!(meta.is_file() && meta.len() == size, "Clipboard file changed");
            wire::u64_write(&mut writer, size)?;
            progress.copy(&mut file, &mut writer, size)?;
        }
        writer.write_all(&[wire::SUCCESS])?;
        writer.flush()?;
        Ok(())
    }

    pub fn serve_formats(
        &self,
        stream: &mut (impl Read + Write),
        decoder: &dyn PhotoDecoder,
        allow_files: bool,
    ) -> Result<()> {
        self.ensure_enabled()?;
        let version = wire::ClipboardVersion::read(stream)?;
        let bundle = wire::clipboard_bundle_read(stream)?;
        self.exchange_formats(stream, decoder, version, bundle, None, allow_files)?;
        Ok(())
    }

    pub fn serve_guest_files(
        &self,
        stream: &mut (impl Read + Write),
        inbox: &Inbox,
        decoder: &dyn PhotoDecoder,
    ) -> Result<()> {
        self.ensure_enabled()?;
        let version = wire::ClipboardVersion::read(stream)?;
        let bundle = wire::clipboard_bundle_read(stream)?;
        let (batch_dir, staged_paths) = inbox.stage_clipboard_tree(stream)?;
        match self.exchange_formats(stream, decoder, version, bundle, Some(&staged_paths), true) {
            Ok(true) => {
                wire::prune_batches(&inbox.clipboard_dir(), 2);
                Ok(())
            }
            Ok(false) => {
                let _ = fs::remove_dir_all(&batch_dir);
                Ok(())
            }
            Err(error) => {
                let _ = fs::remove_dir_all(&batch_dir);
                Err(error)
            }
        }
    }

    pub fn serve_text_sync(
        &self,
        stream: &mut (impl Read + Write),
        with_clear: bool,
    ) -> Result<()> {
        self.ensure_enabled()?;
        let version = wire::ClipboardVersion::read(stream)?;
        let text = wire::clipboard_read(stream)?;
        let snap = self.backend.snapshot()?;
        let reply = if snap.waiting {
            text_reply(snap.epoch, snap.revision, true, false, None)
        } else if version.epoch == snap.epoch && version.revision == snap.revision {
            match text {
                Some(incoming) => {
                    let content = ClipboardContent { text: Some(incoming), ..Default::default() };
                    match self.backend.publish(&version.epoch, version.revision, content)? {
                        PublishOutcome::Accepted(rev) => text_reply(snap.epoch, rev, false, true, None),
                        PublishOutcome::Stale(cur) => text_reply_from_snapshot(cur, with_clear),
                    }
                }
                None => text_reply(snap.epoch, snap.revision, false, false, None),
            }
        } else {
            text_reply_from_snapshot(snap, with_clear)
        };
        let mut staged = vec![wire::SUCCESS];
        reply.write(&mut staged)?;
        stream.write_all(&staged)?;
        Ok(())
    }

    fn exchange_formats(
        &self,
        stream: &mut impl Write,
        decoder: &dyn PhotoDecoder,
        version: wire::ClipboardVersion,
        bundle: Option<wire::ClipboardBundle>,
        guest_files: Option<&[PathBuf]>,
        allow_files: bool,
    ) -> Result<bool> {
        let mut outgoing = ClipboardContent::default();
        let mut undecodable = false;
        if let Some(paths) = guest_files.filter(|p| !p.is_empty()) {
            outgoing.files = paths.to_vec();
        }
        if let Some(bundle) = bundle {
            outgoing.text = bundle.text;
            outgoing.html = bundle.html;
            outgoing.png = match bundle.encoded_photo {
                Some(bytes) => match decoder.decode_to_png(&bytes) {
                    Ok(png) => Some(png),
                    Err(_) => {
                        undecodable = true;
                        None
                    }
                },
                None => bundle.png,
            };
        }

        let snap = self.backend.snapshot()?;
        if snap.waiting {
            return write_bundle_reply(stream, bundle_reply(snap.epoch, snap.revision, true, false, None), false);
        }
        if version.epoch == snap.epoch && version.revision == snap.revision {
            if !outgoing.is_empty() {
                return match self.backend.publish(&version.epoch, version.revision, outgoing)? {
                    PublishOutcome::Accepted(rev) => {
                        write_bundle_reply(stream, bundle_reply(snap.epoch, rev, false, true, None), true)
                    }
                    PublishOutcome::Stale(cur) => {
                        let reply = self.bundle_reply_from_snapshot(cur, allow_files)?;
                        write_bundle_reply(stream, reply, false)
                    }
                };
            }
            return write_bundle_reply(
                stream,
                bundle_reply(snap.epoch, snap.revision, false, undecodable, None),
                false,
            );
        }
        let reply = self.bundle_reply_from_snapshot(snap, allow_files)?;
        write_bundle_reply(stream, reply, false)
    }

    fn bundle_reply_from_snapshot(
        &self,
        snap: HostClipboardSnapshot,
        allow_files: bool,
    ) -> Result<wire::ClipboardBundleReply> {
        if snap.waiting || !snap.from_host {
            return Ok(bundle_reply(snap.epoch, snap.revision, snap.waiting, false, None));
        }
        let files = if allow_files {
            self.resolve_host_files(&snap.epoch, snap.revision, &snap.content.files)?
        } else {
            Vec::new()
        };
        let html = snap.content.html;
        // Omit the Linux path string when copying host files so Explorer pastes CF_HDROP.
        let text = if !files.is_empty() && html.is_none() { None } else { snap.content.text };
        let png = snap.content.png;
        let bundle = (text.is_some() || html.is_some() || png.is_some() || !files.is_empty())
            .then_some(wire::ClipboardBundle { text, html, png, encoded_photo: None, files });
        Ok(bundle_reply(snap.epoch, snap.revision, false, false, bundle))
    }

    fn resolve_host_files(
        &self,
        epoch: &str,
        revision: u64,
        raw_paths: &[PathBuf],
    ) -> Result<Vec<wire::ClipboardFile>> {
        if raw_paths.is_empty() {
            return Ok(Vec::new());
        }
        let cache = self
            .files
            .lock()
            .map_err(|_| anyhow::anyhow!("Clipboard files unavailable"))?;
        if cache.epoch == epoch && cache.revision == revision && !cache.entries.is_empty() {
            return Ok(cache.entries.clone());
        }
        drop(cache);
        let (entries, sources) = collect_clipboard_files(raw_paths)?;
        let mut cache = self.files.lock().map_err(|_| anyhow::anyhow!("Clipboard files unavailable"))?;
        if cache.epoch == epoch && cache.revision >= revision && !cache.entries.is_empty() {
            ensure!(cache.revision == revision, "Clipboard selection changed");
            return Ok(cache.entries.clone());
        }
        cache.epoch = epoch.to_owned();
        cache.revision = revision;
        cache.entries = entries.clone();
        cache.sources = sources;
        Ok(entries)
    }
}

fn text_reply(
    epoch: String,
    revision: u64,
    waiting: bool,
    accepted: bool,
    text: Option<String>,
) -> wire::ClipboardReply {
    wire::ClipboardReply { version: wire::ClipboardVersion { epoch, revision }, waiting, accepted, text }
}

fn text_reply_from_snapshot(snap: HostClipboardSnapshot, with_clear: bool) -> wire::ClipboardReply {
    let text = (!snap.waiting && snap.from_host)
        .then(|| snap.content.text.filter(|t| with_clear || !t.is_empty()))
        .flatten();
    text_reply(snap.epoch, snap.revision, snap.waiting, false, text)
}

fn bundle_reply(
    epoch: String,
    revision: u64,
    waiting: bool,
    accepted: bool,
    bundle: Option<wire::ClipboardBundle>,
) -> wire::ClipboardBundleReply {
    wire::ClipboardBundleReply { version: wire::ClipboardVersion { epoch, revision }, waiting, accepted, bundle }
}

fn write_bundle_reply(
    stream: &mut impl Write,
    reply: wire::ClipboardBundleReply,
    published: bool,
) -> Result<bool> {
    stream.write_all(&[wire::SUCCESS])?;
    reply.write(stream)?;
    Ok(published)
}

pub fn collect_clipboard_files(
    paths: &[PathBuf],
) -> Result<(Vec<wire::ClipboardFile>, HashMap<String, PathBuf>)> {
    let mut valid_roots = Vec::new();
    let mut seen_roots = HashSet::new();
    for path in paths {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        if wire::filename(name).is_err()
            || wire::is_safe_local_entry(path, false).is_err()
            || !seen_roots.insert(name.to_ascii_lowercase())
        {
            continue;
        }
        valid_roots.push(path.clone());
    }
    if valid_roots.is_empty() {
        return Ok((Vec::new(), HashMap::new()));
    }
    let Ok((local_entries, _)) = wire::collect_local_tree(
        &valid_roots,
        wire::MAX_CLIPBOARD_FILES,
        wire::MAX_CLIPBOARD_TOTAL_BYTES,
    ) else {
        return Ok((Vec::new(), HashMap::new()));
    };
    let mut entries = Vec::with_capacity(local_entries.len());
    let mut sources = HashMap::new();
    for item in local_entries {
        match item.source {
            None => entries.push(wire::ClipboardFile {
                id: String::new(),
                relative_path: item.relative_path,
                is_dir: true,
                size: 0,
            }),
            Some(source) => {
                let id = uuid::Uuid::new_v4().simple().to_string();
                entries.push(wire::ClipboardFile {
                    id: id.clone(),
                    relative_path: item.relative_path,
                    is_dir: false,
                    size: item.size,
                });
                sources.insert(id, source);
            }
        }
    }
    Ok((entries, sources))
}
