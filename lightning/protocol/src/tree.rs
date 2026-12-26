//! Module: lightning.protocol.tree
//! Purpose: Bounded local directory-tree collection, streaming, extraction, and batch pruning.
//! Created: 2026-12-24
//! Architecture: Rejects symlinks, reparse points, offline placeholders, reserved Windows names,
//! duplicate roots/paths, and oversized trees on both host and Windows guest.
use crate::wire::{self, clipboard_part, fail, filename, u64_read, u64_write};
use std::{
    collections::HashSet,
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

pub const MAX_CLIPBOARD_FILES: usize = 4096;
pub const MAX_CLIPBOARD_TOTAL_BYTES: u64 = wire::MAX_FILE_BYTES;
pub const MAX_CLIPBOARD_PATH_BYTES: usize = 1024;
pub const MAX_CLIPBOARD_DEPTH: usize = 32;

pub fn relative_path(path: &str) -> io::Result<()> {
    if path.is_empty()
        || path.len() > MAX_CLIPBOARD_PATH_BYTES
        || path.starts_with('/')
        || path.ends_with('/')
        || path.contains('\\')
    {
        return Err(fail("Unsafe relative path"));
    }
    let mut segments = 0usize;
    for segment in path.split('/') {
        segments += 1;
        if segments > MAX_CLIPBOARD_DEPTH {
            return Err(fail("Path nesting exceeds limit"));
        }
        filename(segment)?;
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalTreeEntry {
    pub relative_path: String,
    pub source: Option<PathBuf>,
    pub size: u64,
}

pub fn is_safe_local_entry(path: &Path, _check_ancestors: bool) -> io::Result<Metadata> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const UNAVAILABLE: u32 = 0x400 | 0x1000 | 0x40000 | 0x400000;
        if _check_ancestors {
            for ancestor in path.ancestors().filter(|p| p.has_root()) {
                if fs::symlink_metadata(ancestor)?.file_attributes() & UNAVAILABLE != 0 {
                    return Err(fail("Unsupported reparse or offline ancestor"));
                }
            }
        }
        let meta = fs::symlink_metadata(path)?;
        if meta.file_attributes() & UNAVAILABLE != 0 || (!meta.is_file() && !meta.is_dir()) {
            return Err(fail("Unsupported local entry"));
        }
        Ok(meta)
    }
    #[cfg(not(windows))]
    {
        let meta = fs::symlink_metadata(path)?;
        let kind = meta.file_type();
        if kind.is_symlink() || (!kind.is_file() && !kind.is_dir()) {
            return Err(fail("Unsupported local entry"));
        }
        Ok(meta)
    }
}

pub fn open_safe_local_file(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        const UNAVAILABLE: u32 = 0x400 | 0x1000 | 0x40000 | 0x400000;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(0x00200000)
            .open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.file_attributes() & UNAVAILABLE != 0 {
            return Err(fail("Unsupported local file"));
        }
        Ok(file)
    }
    #[cfg(not(windows))]
    {
        if fs::symlink_metadata(path)?.file_type().is_symlink() {
            return Err(fail("Symlink file is not allowed"));
        }
        let file = File::open(path)?;
        if !file.metadata()?.is_file() {
            return Err(fail("Unsupported local file"));
        }
        Ok(file)
    }
}

fn collect_local_subtree(
    source: &Path,
    relative: &str,
    depth: usize,
    is_root: bool,
    max_entries: usize,
    max_bytes: u64,
    entries: &mut Vec<LocalTreeEntry>,
    total_bytes: &mut u64,
) -> io::Result<()> {
    if depth > MAX_CLIPBOARD_DEPTH {
        return Err(fail("Path nesting exceeds limit"));
    }
    relative_path(relative)?;
    let meta = match is_safe_local_entry(source, is_root) {
        Ok(meta) => meta,
        Err(err) if is_root => return Err(err),
        // Inside a directory tree, skip nested symlinks/junctions/offline placeholders.
        Err(_) => return Ok(()),
    };
    if entries.len() >= max_entries {
        return Err(fail("Transfer file count exceeds limit"));
    }
    if meta.is_file() {
        let size = meta.len();
        if size > wire::MAX_FILE_BYTES {
            return Err(fail("File exceeds the 8 GiB transfer limit"));
        }
        *total_bytes = total_bytes
            .checked_add(size)
            .ok_or_else(|| fail("Transfer size exceeds limit"))?;
        if *total_bytes > max_bytes {
            return Err(fail("Transfer size exceeds limit"));
        }
        entries.push(LocalTreeEntry {
            relative_path: relative.to_owned(),
            source: Some(source.to_path_buf()),
            size,
        });
    } else if meta.is_dir() {
        entries.push(LocalTreeEntry {
            relative_path: relative.to_owned(),
            source: None,
            size: 0,
        });
        let mut children: Vec<PathBuf> = fs::read_dir(source)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        children.sort();
        for child in children {
            let Some(name) = child.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if filename(name).is_err() {
                continue;
            }
            let child_rel = format!("{relative}/{name}");
            collect_local_subtree(
                &child,
                &child_rel,
                depth + 1,
                false,
                max_entries,
                max_bytes,
                entries,
                total_bytes,
            )?;
        }
    }
    Ok(())
}

pub fn collect_local_tree(
    roots: &[PathBuf],
    max_entries: usize,
    max_bytes: u64,
) -> io::Result<(Vec<LocalTreeEntry>, u64)> {
    if roots.is_empty() || roots.len() > max_entries {
        return Err(fail("Invalid transfer root count"));
    }
    let mut entries = Vec::new();
    let mut total_bytes = 0u64;
    let mut seen_roots = HashSet::with_capacity(roots.len());
    for root in roots {
        let name = root
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| fail("Filename must be UTF-8"))?;
        filename(name)?;
        if !seen_roots.insert(name.to_ascii_lowercase()) {
            return Err(fail("Duplicate root entry name"));
        }
        collect_local_subtree(
            root,
            name,
            1,
            true,
            max_entries,
            max_bytes,
            &mut entries,
            &mut total_bytes,
        )?;
    }
    if entries.is_empty() {
        return Err(fail("No transferable entries found"));
    }
    Ok((entries, total_bytes))
}

pub fn write_collected_tree(
    writer: &mut impl Write,
    entries: &[LocalTreeEntry],
    max_bytes: u64,
) -> io::Result<()> {
    write_tree_from(writer, entries, max_bytes, 0).map(drop)
}

/// The cursor includes framing bytes. A disconnect in the middle of a UTF-8
/// name or a length field must resume just as precisely as one inside a file.
pub fn write_tree_from(
    writer: &mut impl Write,
    entries: &[LocalTreeEntry],
    max_bytes: u64,
    mut skip: u64,
) -> io::Result<std::sync::Arc<crate::progress::CopyProgress>> {
    if entries.is_empty() {
        return Err(fail("Empty tree transfer"));
    }
    let total = entries.iter().try_fold(0u64, |sum, e| {
        sum.checked_add(e.size).filter(|n| *n <= max_bytes)
            .ok_or_else(|| fail("Transfer size exceeds limit"))
    })?;
    let progress = crate::progress::CopyProgress::start(Some(total), entries.len());
    let mut header = Vec::new();
    u64_write(&mut header, entries.len() as u64)?;
    for entry in entries {
        relative_path(&entry.relative_path)?;
        header.push(u8::from(entry.source.is_none()));
        u64_write(&mut header, entry.relative_path.len() as u64)?;
        header.extend_from_slice(entry.relative_path.as_bytes());
        if entry.source.is_some() {
            u64_write(&mut header, entry.size)?;
        }
        let prefix = skip.min(header.len() as u64);
        writer.write_all(&header[prefix as usize..])?;
        skip -= prefix;
        header.clear();
        if let Some(path) = &entry.source {
            let mut file = open_safe_local_file(path)?;
            if file.metadata()?.len() != entry.size {
                return Err(fail("File changed during transfer"));
            }
            let offset = skip.min(entry.size);
            if offset > 0 {
                file.seek(SeekFrom::Start(offset))?;
                progress.resume_bytes(offset);
                skip -= offset;
            }
            progress.copy(&mut file, writer, entry.size - offset)?;
        } else {
            progress.finish_item();
        }
    }
    if skip != 0 {
        return Err(fail("Offset past end of tree"));
    }
    Ok(progress)
}

fn resolve_tree_target(
    destination: &Path,
    rel: &str,
    top_names: &mut Vec<String>,
    seen_paths: &mut HashSet<String>,
) -> io::Result<PathBuf> {
    relative_path(rel)?;
    if !seen_paths.insert(rel.to_ascii_lowercase()) {
        return Err(fail("Duplicate path in tree transfer"));
    }
    let mut target = destination.to_path_buf();
    let mut first_segment = None;
    for segment in rel.split('/') {
        if first_segment.is_none() {
            first_segment = Some(segment);
        }
        target.push(segment);
    }
    if let Some(root_name) = first_segment {
        if !top_names.iter().any(|n| n.eq_ignore_ascii_case(root_name)) {
            top_names.push(root_name.to_owned());
        }
    }
    Ok(target)
}

pub fn copy_collected_tree(
    entries: &[LocalTreeEntry],
    destination: &Path,
    max_bytes: u64,
) -> io::Result<Vec<String>> {
    if entries.is_empty() {
        return Err(fail("Empty tree transfer"));
    }
    let mut top_names = Vec::new();
    let mut seen_paths = HashSet::with_capacity(entries.len());
    let progress = crate::progress::CopyProgress::start(
        Some(entries.iter().map(|e| e.size).sum()), entries.len(),
    );
    progress.phase("Preparing files");
    let mut copied_bytes = 0u64;
    for entry in entries {
        let target = resolve_tree_target(
            destination,
            &entry.relative_path,
            &mut top_names,
            &mut seen_paths,
        )?;
        match &entry.source {
            None => {
                fs::create_dir_all(&target)?;
                progress.finish_item();
            }
            Some(path) => {
                let mut source = open_safe_local_file(path)?;
                let size = source.metadata()?.len();
                copied_bytes = copied_bytes
                    .checked_add(size)
                    .ok_or_else(|| fail("Transfer size exceeds limit"))?;
                if copied_bytes > max_bytes {
                    return Err(fail("Transfer size exceeds limit"));
                }
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                let mut out = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)?;
                progress.copy(&mut source, &mut out, size)?;
                out.flush()?;
            }
        }
    }
    Ok(top_names)
}

pub fn read_tree(
    reader: &mut impl Read,
    destination: &Path,
    max_entries: usize,
    max_bytes: u64,
    check_budget: impl FnMut(u64) -> io::Result<()>,
) -> io::Result<Vec<String>> {
    read_sized_tree(reader, destination, max_entries, max_bytes, None, check_budget)
}

pub fn read_sized_tree(
    reader: &mut impl Read,
    destination: &Path,
    max_entries: usize,
    max_bytes: u64,
    expected: Option<u64>,
    mut check_budget: impl FnMut(u64) -> io::Result<()>,
) -> io::Result<Vec<String>> {
    let count = u64_read(reader)?;
    if count == 0 || count > max_entries as u64 {
        return Err(fail("Tree entry count exceeds limit"));
    }
    let mut top_names = Vec::new();
    let progress = crate::progress::CopyProgress::start(expected, count as usize);
    let mut seen_paths = HashSet::with_capacity(count as usize);
    let mut total_bytes = 0u64;
    for _ in 0..count {
        let mut kind = [0u8; 1];
        reader.read_exact(&mut kind)?;
        let is_dir = match kind[0] {
            0 => false,
            1 => true,
            _ => return Err(fail("Unknown tree entry kind")),
        };
        let rel = String::from_utf8(clipboard_part(reader, MAX_CLIPBOARD_PATH_BYTES)?)
            .map_err(io::Error::other)?;
        let target = resolve_tree_target(destination, &rel, &mut top_names, &mut seen_paths)?;
        if is_dir {
            fs::create_dir_all(&target)?;
            progress.finish_item();
        } else {
            let size = u64_read(reader)?;
            total_bytes = total_bytes
                .checked_add(size)
                .ok_or_else(|| fail("Transfer size exceeds limit"))?;
            if total_bytes > max_bytes {
                return Err(fail("Transfer size exceeds limit"));
            }
            check_budget(total_bytes)?;
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)?;
            progress.copy(reader, &mut file, size)?;
            file.flush()?;
        }
    }
    if expected.is_some_and(|bytes| bytes != total_bytes) {
        return Err(fail("Incomplete transfer"));
    }
    Ok(top_names)
}

pub fn prune_batches(root: &Path, keep: usize) {
    let Ok(read_dir) = fs::read_dir(root) else {
        return;
    };
    let mut batches: Vec<PathBuf> = read_dir
        .filter_map(|e| e.ok())
        .filter(|e| {
            !e.file_name().to_string_lossy().starts_with('.')
                && e.file_type().is_ok_and(|t| t.is_dir())
        })
        .map(|e| e.path())
        .collect();
    batches.sort();
    while batches.len() > keep {
        let oldest = batches.remove(0);
        let _ = fs::remove_dir_all(oldest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resumes_every_byte_including_headers_and_multibyte_names() {
        let root = std::env::temp_dir().join(format!("tree-resume-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("ação"), b"abc").unwrap();
        fs::write(root.join("empty"), b"").unwrap();
        fs::write(root.join("more"), b"defg").unwrap();
        let (entries, _) = collect_local_tree(&[root.clone()], 8, 7).unwrap();
        let mut data = Vec::new();
        write_collected_tree(&mut data, &entries, 7).unwrap();
        for i in 0..=data.len() {
            let mut tail = Vec::new();
            write_tree_from(&mut tail, &entries, 7, i as u64).unwrap();
            assert_eq!(tail, data[i..]);
        }
        assert!(write_tree_from(&mut Vec::new(), &entries, 7, data.len() as u64 + 1).is_err());
        assert!(write_tree_from(&mut Vec::new(), &entries, 6, 0).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn tree_round_trip_preserves_nested_files_and_empty_folders() {
        let temp = std::env::temp_dir().join(format!(
            "ql-wire-tree-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let src = temp.join("src");
        let dst = temp.join("dst");
        let copy_dst = temp.join("copy_dst");
        fs::create_dir_all(src.join("Folder A/nested")).unwrap();
        fs::create_dir_all(src.join("Folder A/empty_dir")).unwrap();
        fs::write(src.join("Folder A/nested/hello.txt"), b"hello tree").unwrap();
        fs::write(src.join("top.bin"), [1u8, 2, 3, 4]).unwrap();

        let roots = vec![src.join("Folder A"), src.join("top.bin")];
        let (entries, bytes) =
            collect_local_tree(&roots, MAX_CLIPBOARD_FILES, MAX_CLIPBOARD_TOTAL_BYTES).unwrap();
        assert_eq!(bytes, 14);

        fs::create_dir_all(&copy_dst).unwrap();
        let copied_roots =
            copy_collected_tree(&entries, &copy_dst, MAX_CLIPBOARD_TOTAL_BYTES).unwrap();
        assert_eq!(copied_roots, vec!["Folder A", "top.bin"]);
        assert!(copy_dst.join("Folder A/empty_dir").is_dir());
        assert_eq!(
            fs::read(copy_dst.join("Folder A/nested/hello.txt")).unwrap(),
            b"hello tree"
        );

        let mut wire_bytes = Vec::new();
        write_collected_tree(&mut wire_bytes, &entries, MAX_CLIPBOARD_TOTAL_BYTES).unwrap();
        fs::create_dir_all(&dst).unwrap();
        let top_names = read_tree(
            &mut wire_bytes.as_slice(),
            &dst,
            MAX_CLIPBOARD_FILES,
            MAX_CLIPBOARD_TOTAL_BYTES,
            |_| Ok(()),
        )
        .unwrap();
        assert_eq!(top_names, vec!["Folder A", "top.bin"]);
        assert!(dst.join("Folder A/empty_dir").is_dir());
        assert_eq!(
            fs::read(dst.join("Folder A/nested/hello.txt")).unwrap(),
            b"hello tree"
        );
        assert_eq!(fs::read(dst.join("top.bin")).unwrap(), [1, 2, 3, 4]);

        // Duplicate root names (case-insensitive) are rejected.
        let dup = vec![src.join("top.bin"), copy_dst.join("top.bin")];
        assert!(collect_local_tree(&dup, MAX_CLIPBOARD_FILES, MAX_CLIPBOARD_TOTAL_BYTES).is_err());

        // Batch pruning preserves hidden .tmp staging dirs and keeps newest N.
        let batches = temp.join("batches");
        fs::create_dir_all(batches.join(".tmp-inflight")).unwrap();
        for name in ["0001-a", "0002-b", "0003-c"] {
            fs::create_dir_all(batches.join(name)).unwrap();
        }
        prune_batches(&batches, 2);
        assert!(batches.join(".tmp-inflight").is_dir());
        assert!(!batches.join("0001-a").exists());
        assert!(batches.join("0002-b").is_dir());
        assert!(batches.join("0003-c").is_dir());

        let _ = fs::remove_dir_all(temp);
    }
}
