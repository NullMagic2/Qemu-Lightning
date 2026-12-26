//! Module: lightning.transfers.virtual_stream
//! Purpose: Direct on-demand streaming between Ubuntu and Windows for both drag-and-drop and clipboard.
//! Created: 2026-12-26
//! Architecture:
//!   - Host -> Guest: COM `VirtualFilesData` (`CFSTR_FILEDESCRIPTORW` + `CFSTR_FILECONTENTS` IStream
//!     + `IDataObjectAsyncCapability`) streams directly from host via `HOST_STREAM_READ`, triggering
//!     Windows Explorer's native copy progress dialog with zero intermediate guest staging copies.
//!   - Guest -> Host: `serve_guest_stream_reads` serves byte-range reads from Windows files directly
//!     to the host's read-only FUSE mount so Ubuntu / Nautilus shows its native copy progress dialog.

use super::{
    win32::{
        clipboard,
        com::{self, ComPtr, StreamReader, VirtualDataProvider, DROPEFFECT_COPY},
        shell_drop,
    },
    wire, Client,
};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    net::TcpStream,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

/// One virtual file or directory offered by the host for on-demand streaming into Windows.
#[derive(Clone)]
pub struct VirtualEntry {
    pub stream_id: String,
    pub entry_index: u32,
    pub relative_path: String,
    pub is_dir: bool,
    pub size: u64,
}

/// On-demand TCP-backed COM `IStream` reader for a single host file.
struct HostFileStream {
    client: Client,
    stream_id: String,
    entry_index: u32,
    size: u64,
    pos: u64,
    socket: Option<TcpStream>,
    _keepalive: Arc<()>,
}

impl HostFileStream {
    fn open_socket(&mut self) -> io::Result<()> {
        let remaining = self.size.saturating_sub(self.pos);
        let mut socket = self.client.connect(wire::HOST_STREAM_READ)?;
        wire::text_write(&mut socket, &self.stream_id)?;
        wire::u64_write(&mut socket, u64::from(self.entry_index))?;
        wire::u64_write(&mut socket, self.pos)?;
        wire::u64_write(&mut socket, remaining)?;
        socket.flush()?;
        wire::check_status(&mut socket)?;
        let declared = wire::u64_read(&mut socket)?;
        if declared != remaining {
            return Err(wire::fail("Host file size changed during transfer"));
        }
        self.socket = Some(socket);
        Ok(())
    }
}

impl StreamReader for HostFileStream {
    fn size(&self) -> u64 {
        self.size
    }

    fn position(&self) -> u64 {
        self.pos
    }

    fn read_bytes(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.size || buf.is_empty() {
            return Ok(0);
        }
        if self.socket.is_none() {
            self.open_socket()?;
        }
        let max_read = (self.size - self.pos).min(buf.len() as u64) as usize;
        let sock = self.socket.as_mut().unwrap();
        loop {
            match sock.read(&mut buf[..max_read]) {
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Ok(0) => {
                    self.socket = None;
                    return Ok(0);
                }
                Ok(n) => {
                    self.pos += n as u64;
                    if self.pos >= self.size {
                        self.socket = None;
                    }
                    return Ok(n);
                }
                Err(err) => {
                    self.socket = None;
                    return Err(err);
                }
            }
        }
    }

    fn seek_to(&mut self, pos: u64) -> io::Result<u64> {
        let clamped = pos.min(self.size);
        if clamped != self.pos {
            self.socket = None;
            self.pos = clamped;
        }
        Ok(self.pos)
    }
}

/// COM `IDataObject` + `IDataObjectAsyncCapability` provider backed by host `HOST_STREAM_READ`.
pub struct VirtualFilesData {
    client: Client,
    entries: Vec<VirtualEntry>,
    extra_formats: Vec<(u16, Vec<u8>)>,
    done_ids: Vec<String>,
    done_sent: AtomicBool,
    keepalive: Arc<()>,
    cf_descriptor: u16,
    cf_contents: u16,
    cf_drop_effect: u16,
}

impl VirtualFilesData {
    pub fn new(
        client: Client,
        entries: Vec<VirtualEntry>,
        extra_formats: Vec<(u16, Vec<u8>)>,
        done_ids: Vec<String>,
    ) -> Self {
        Self {
            client,
            entries,
            extra_formats,
            done_ids,
            done_sent: AtomicBool::new(false),
            keepalive: Arc::new(()),
            cf_descriptor: clipboard::register_format(shell_drop::FILE_GROUP_DESCRIPTOR_W_NAME)
                as u16,
            cf_contents: clipboard::register_format(shell_drop::FILE_CONTENTS_NAME) as u16,
            cf_drop_effect: clipboard::register_format(shell_drop::PREFERRED_DROP_EFFECT_NAME)
                as u16,
        }
    }

    pub fn keepalive(&self) -> Arc<()> {
        Arc::clone(&self.keepalive)
    }

    fn notify_done(&self) {
        if self.done_ids.is_empty() || self.done_sent.swap(true, Ordering::AcqRel) {
            return;
        }
        for id in &self.done_ids {
            if let Ok(mut sock) = self.client.connect(wire::HOST_STREAM_DONE) {
                let _ = wire::text_write(&mut sock, id);
                let _ = sock.flush();
                let _ = wire::check_status(&mut sock);
            }
        }
    }
}

impl Drop for VirtualFilesData {
    fn drop(&mut self) {
        self.notify_done();
    }
}

impl VirtualDataProvider for VirtualFilesData {
    fn file_contents_format(&self) -> u16 {
        self.cf_contents
    }

    fn entry_count(&self) -> usize {
        self.entries.len()
    }

    fn hglobal_formats(&self) -> Vec<u16> {
        let mut formats = Vec::with_capacity(2 + self.extra_formats.len());
        if self.cf_descriptor != 0 {
            formats.push(self.cf_descriptor);
        }
        if self.cf_drop_effect != 0 {
            formats.push(self.cf_drop_effect);
        }
        for &(fmt, _) in &self.extra_formats {
            if fmt != 0 && !formats.contains(&fmt) {
                formats.push(fmt);
            }
        }
        formats
    }

    fn render_hglobal(&self, format: u16) -> Option<Vec<u8>> {
        if format == self.cf_descriptor {
            let descriptor = shell_drop::encode_file_group_descriptor_w(
                self.entries
                    .iter()
                    .map(|e| (e.relative_path.as_str(), e.is_dir, e.size)),
            );
            return Some(descriptor);
        }
        if format == self.cf_drop_effect {
            return Some(DROPEFFECT_COPY.to_le_bytes().to_vec());
        }
        self.extra_formats
            .iter()
            .find(|(fmt, _)| *fmt == format)
            .map(|(_, bytes)| bytes.clone())
    }

    fn open_file_stream(&self, index: usize) -> Option<ComPtr> {
        let entry = self.entries.get(index)?;
        if entry.is_dir {
            return None;
        }
        Some(com::create_istream(HostFileStream {
            client: self.client.clone(),
            stream_id: entry.stream_id.clone(),
            entry_index: entry.entry_index,
            size: entry.size,
            pos: 0,
            socket: None,
            _keepalive: Arc::clone(&self.keepalive),
        }))
    }

    fn on_end_operation(&self) {
        self.notify_done();
    }
}

/// Fetch a host drop manifest without downloading any file bytes.
pub fn fetch_host_manifest(client: &Client, ids: &[String]) -> io::Result<Vec<VirtualEntry>> {
    let mut all = Vec::new();
    for id in ids {
        let mut stream = client.connect(wire::HOST_STREAM_MANIFEST)?;
        wire::text_write(&mut stream, id)?;
        stream.flush()?;
        wire::check_status(&mut stream)?;
        let entries = wire::read_stream_manifest(&mut stream)?;
        for (idx, entry) in entries.into_iter().enumerate() {
            all.push(VirtualEntry {
                stream_id: id.clone(),
                entry_index: idx as u32,
                relative_path: entry.relative_path,
                is_dir: entry.is_dir,
                size: entry.size,
            });
        }
    }
    if all.is_empty() {
        return Err(wire::fail("Empty host stream manifest"));
    }
    Ok(all)
}

/// Serve byte-range requests from the host's read-only FUSE mount directly out of local Windows files.
pub fn serve_guest_stream_reads(mut stream: TcpStream, sources: Vec<Option<PathBuf>>) {
    let mut cached: Option<(u32, File, u64)> = None;
    let mut buf = vec![0u8; 512 * 1024];
    loop {
        let mut req = [0u8; 16];
        if stream.read_exact(&mut req).is_err() {
            return;
        }
        let entry_index = u32::from_le_bytes([req[0], req[1], req[2], req[3]]);
        if entry_index == wire::GUEST_STREAM_CLOSE {
            return;
        }
        let offset = u64::from_le_bytes([
            req[4], req[5], req[6], req[7], req[8], req[9], req[10], req[11],
        ]);
        let len = u32::from_le_bytes([req[12], req[13], req[14], req[15]]) as usize;
        let read_result = (|| -> io::Result<usize> {
            let Some(Some(path)) = sources.get(entry_index as usize) else {
                return Err(wire::fail("Invalid guest stream entry"));
            };
            let need_open = cached
                .as_ref()
                .is_none_or(|(idx, _, _)| *idx != entry_index);
            if need_open {
                let file = wire::open_safe_local_file(path)?;
                cached = Some((entry_index, file, 0));
            }
            let (_, file, cur_pos) = cached.as_mut().unwrap();
            if *cur_pos != offset {
                file.seek(SeekFrom::Start(offset))?;
                *cur_pos = offset;
            }
            let want = len.min(buf.len());
            let mut got = 0usize;
            while got < want {
                match file.read(&mut buf[got..want]) {
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                    Ok(0) => break,
                    Ok(n) => got += n,
                    Err(err) => return Err(err),
                }
            }
            *cur_pos += got as u64;
            Ok(got)
        })();
        match read_result {
            Ok(n) => {
                let mut hdr = [0u8; 5];
                hdr[0] = wire::SUCCESS;
                hdr[1..5].copy_from_slice(&(n as u32).to_le_bytes());
                if stream.write_all(&hdr).is_err()
                    || (n > 0 && stream.write_all(&buf[..n]).is_err())
                    || stream.flush().is_err()
                {
                    return;
                }
            }
            Err(_) => {
                cached = None;
                let hdr = [wire::FAILURE, 0, 0, 0, 0];
                if stream.write_all(&hdr).is_err() || stream.flush().is_err() {
                    return;
                }
            }
        }
    }
}
