//! Module: lightning.transfers.win32.shell_drop
//! Purpose: Unified Rust CF_HDROP (DROPFILES), Shell IDList Array (CIDA), and HDROP path extractor.
//! Created: 2026-12-24
//! Architecture: Shared by OLE drag-and-drop and Windows clipboard file/folder sync so Explorer
//! receives identical CF_HDROP + Shell IDList Array payloads across both paths.

#![allow(dead_code)]

use std::path::PathBuf;
#[cfg(windows)]
use {
    super::{
        clipboard::{self, CF_HDROP},
        com::DataObjectProvider,
        shell::{self, HdropRef, OwnedPidl},
        GlobalBuffer,
    },
    lightning_protocol::wire,
    std::{
        collections::HashSet,
        ffi::OsString,
        io,
        os::windows::ffi::{OsStrExt, OsStringExt},
        path::Component,
    },
};

pub const DROPFILES_HEADER_BYTES: usize = 20;
pub const CF_HDROP_U16: u16 = 15;
pub const SHELL_ID_LIST_FORMAT_NAME: &str = "Shell IDList Array";

/// Build a Win32 UTF-16 `DROPFILES` (`CF_HDROP`) buffer from UTF-16 path slices.
pub fn encode_drop_files_wide<I, S>(paths: I) -> Vec<u8>
where
    I: IntoIterator<Item = S>,
    S: AsRef<[u16]>,
{
    // DROPFILES is 20 bytes on both Windows ABIs: pFiles = 20, fWide = TRUE (1).
    let mut data = vec![0u8; DROPFILES_HEADER_BYTES];
    data[0] = DROPFILES_HEADER_BYTES as u8;
    data[16] = 1;
    for path in paths {
        for &unit in path.as_ref() {
            data.extend_from_slice(&unit.to_le_bytes());
        }
        data.extend_from_slice(&[0, 0]);
    }
    data.extend_from_slice(&[0, 0]);
    data
}

/// Build a Win32 UTF-16 `DROPFILES` (`CF_HDROP`) buffer from local filesystem paths.
pub fn drop_files_bytes(paths: &[PathBuf]) -> Vec<u8> {
    let wide_paths: Vec<Vec<u16>> = paths
        .iter()
        .map(|path| {
            #[cfg(windows)]
            {
                path.as_os_str().encode_wide().collect()
            }
            #[cfg(not(windows))]
            {
                path.to_string_lossy().encode_utf16().collect()
            }
        })
        .collect();
    encode_drop_files_wide(wide_paths)
}

/// Parse a UTF-16 `DROPFILES` (`CF_HDROP`) payload back into UTF-16 path slices.
pub fn decode_drop_files_wide(bytes: &[u8]) -> Option<Vec<Vec<u16>>> {
    if bytes.len() < DROPFILES_HEADER_BYTES + 2 {
        return None;
    }
    let p_files = u32::from_le_bytes(bytes[0..4].try_into().ok()?) as usize;
    let f_wide = u32::from_le_bytes(bytes[16..20].try_into().ok()?);
    if p_files < DROPFILES_HEADER_BYTES || p_files > bytes.len() || f_wide != 1 {
        return None;
    }
    let payload = &bytes[p_files..];
    if payload.len() % 2 != 0 {
        return None;
    }
    let units: Vec<u16> = payload
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect();
    let mut paths = Vec::new();
    let mut start = 0usize;
    while start < units.len() {
        if units[start] == 0 {
            return Some(paths);
        }
        let rel_end = units[start..].iter().position(|&u| u == 0)?;
        paths.push(units[start..start + rel_end].to_vec());
        start += rel_end + 1;
    }
    None
}

/// Build a Win32 `CIDA` (`Shell IDList Array`) payload from absolute PIDL byte slices,
/// using an empty desktop root PIDL (`[0, 0]`) as parent so mixed-folder batches resolve.
pub fn encode_cida_from_pidls(pidls: &[&[u8]]) -> Vec<u8> {
    let header = (pidls.len() + 2) * size_of::<u32>();
    // Reserve header + 2-byte empty desktop root PIDL (mkid.cb = 0).
    let mut bytes = vec![0u8; header + size_of::<u16>()];
    bytes[..4].copy_from_slice(&(pidls.len() as u32).to_le_bytes());
    bytes[4..8].copy_from_slice(&(header as u32).to_le_bytes());
    for (index, pidl) in pidls.iter().enumerate() {
        let offset = bytes.len() as u32;
        let entry = (index + 2) * size_of::<u32>();
        bytes[entry..entry + 4].copy_from_slice(&offset.to_le_bytes());
        bytes.extend_from_slice(pidl);
    }
    bytes
}

/// Parse a `CIDA` (`Shell IDList Array`) buffer into `(root_pidl, child_pidls)`.
pub fn decode_cida_pidls(bytes: &[u8]) -> Option<(&[u8], Vec<&[u8]>)> {
    if bytes.len() < 8 {
        return None;
    }
    let count = u32::from_le_bytes(bytes[0..4].try_into().ok()?) as usize;
    let header_len = count.checked_add(2)?.checked_mul(size_of::<u32>())?;
    if bytes.len() < header_len {
        return None;
    }
    let mut offsets = Vec::with_capacity(count + 1);
    for idx in 0..=count {
        let pos = (idx + 1) * size_of::<u32>();
        let off = u32::from_le_bytes(bytes[pos..pos + 4].try_into().ok()?) as usize;
        if off < header_len || off > bytes.len() {
            return None;
        }
        offsets.push(off);
    }
    let mut slices = Vec::with_capacity(count + 1);
    for (i, &start) in offsets.iter().enumerate() {
        let end = offsets.get(i + 1).copied().unwrap_or(bytes.len());
        if end < start {
            return None;
        }
        slices.push(&bytes[start..end]);
    }
    let root = slices.remove(0);
    Some((root, slices))
}

/// Validate a raw UTF-16 Windows path as a drive-absolute local DOS path (`X:\...`)
/// without device prefixes, alternate data streams (`:`), or excessive length.
pub fn is_valid_local_dos_wide_path(raw: &[u16]) -> bool {
    const COLON: u16 = b':' as u16;
    const BACKSLASH: u16 = b'\\' as u16;
    if !(3..32768).contains(&raw.len()) {
        return false;
    }
    if raw[0] > 127 || !(raw[0] as u8).is_ascii_alphabetic() {
        return false;
    }
    if raw[1] != COLON || raw[2] != BACKSLASH {
        return false;
    }
    !raw[3..].contains(&COLON)
}

#[cfg(windows)]
pub fn register_shell_id_list_format() -> u32 {
    clipboard::register_format(SHELL_ID_LIST_FORMAT_NAME)
}

/// Build a `CIDA` (`Shell IDList Array`) payload from local paths using `ILCreateFromPathW`.
#[cfg(windows)]
pub fn shell_item_bytes(paths: &[PathBuf]) -> Option<Vec<u8>> {
    let mut owned = Vec::with_capacity(paths.len());
    for path in paths {
        owned.push(OwnedPidl::from_path(path)?);
    }
    let slices: Vec<&[u8]> = owned.iter().map(OwnedPidl::as_bytes).collect();
    Some(encode_cida_from_pidls(&slices))
}

/// Build clipboard `(format_id, GlobalBuffer)` items for `paths`:
/// always includes `CF_HDROP`, and also includes `Shell IDList Array` when resolvable.
#[cfg(windows)]
pub fn build_clipboard_drop_items(
    paths: &[PathBuf],
    shell_id_list_format: u32,
) -> io::Result<Vec<(u32, GlobalBuffer)>> {
    let mut items = Vec::with_capacity(2);
    items.push((CF_HDROP, GlobalBuffer::from_bytes(&drop_files_bytes(paths))?));
    if shell_id_list_format != 0 {
        if let Some(cida) = shell_item_bytes(paths) {
            items.push((shell_id_list_format, GlobalBuffer::from_bytes(&cida)?));
        }
    }
    Ok(items)
}

/// Extract and validate safe, unique local DOS paths (files or folders) from a Win32 `HDROP`.
#[cfg(windows)]
pub fn paths_from_drop(drop: HdropRef<'_>, max_items: usize) -> Vec<PathBuf> {
    let count = drop.count();
    if count == 0 || count as usize > max_items {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(count as usize);
    let mut seen_roots = HashSet::with_capacity(count as usize);
    for index in 0..count {
        let Some(raw) = drop.file_wide(index) else {
            return Vec::new();
        };
        if !is_valid_local_dos_wide_path(&raw) {
            return Vec::new();
        }
        let root = [raw[0], b':' as u16, b'\\' as u16, 0];
        if !matches!(shell::get_drive_type(&root), 2 | 3 | 5 | 6) {
            return Vec::new();
        }
        let path = PathBuf::from(OsString::from_wide(&raw));
        if path.components().any(|c| matches!(c, Component::ParentDir)) {
            return Vec::new();
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            return Vec::new();
        };
        if wire::filename(name).is_err()
            || !seen_roots.insert(name.to_ascii_lowercase())
            || wire::is_safe_local_entry(&path, true).is_err()
        {
            return Vec::new();
        }
        out.push(path);
    }
    out
}

/// Unified OLE `IDataObject` provider serving `CF_HDROP` and `Shell IDList Array`.
#[cfg(windows)]
pub struct ShellDropDataObject {
    files: Vec<PathBuf>,
    shell_id_list: u16,
}

#[cfg(windows)]
impl ShellDropDataObject {
    pub fn new(files: Vec<PathBuf>) -> Self {
        Self {
            files,
            shell_id_list: register_shell_id_list_format() as u16,
        }
    }
}

#[cfg(windows)]
impl DataObjectProvider for ShellDropDataObject {
    fn supported_formats(&self) -> Vec<u16> {
        if self.shell_id_list == 0 {
            vec![CF_HDROP_U16]
        } else {
            vec![CF_HDROP_U16, self.shell_id_list]
        }
    }

    fn render_format(&self, format: u16) -> Option<Vec<u8>> {
        if format == CF_HDROP_U16 {
            Some(drop_files_bytes(&self.files))
        } else if self.shell_id_list != 0 && format == self.shell_id_list {
            shell_item_bytes(&self.files)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_files_round_trips_single_batch_and_nested_folders() {
        let cases: &[&[&str]] = &[
            &[r"C:\Users\demo\Downloads\Qemu\report.pdf"],
            &[
                r"C:\Users\demo\Downloads\Qemu\a café.txt",
                r"D:\Projects\nested\folder",
                r"C:\Temp\photo 🌈.png",
            ],
            &[r"C:\Batch\dir\sub\leaf.bin"],
        ];
        for paths in cases {
            let owned: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
            let raw = drop_files_bytes(&owned);
            assert_eq!(u32::from_le_bytes(raw[0..4].try_into().unwrap()), 20);
            assert_eq!(u32::from_le_bytes(raw[16..20].try_into().unwrap()), 1);
            assert!(raw.ends_with(&[0, 0, 0, 0]));
            let decoded = decode_drop_files_wide(&raw).unwrap();
            let strings: Vec<String> = decoded
                .into_iter()
                .map(|units| String::from_utf16(&units).unwrap())
                .collect();
            let expected: Vec<String> = paths.iter().map(|s| (*s).to_owned()).collect();
            assert_eq!(strings, expected);
        }
    }

    #[test]
    fn cida_encoding_and_decoding_preserves_root_and_child_pidls() {
        let p1 = [0x06, 0x00, 0x1f, 0x50, 0x00, 0x00];
        let p2 = [0x08, 0x00, 0x32, 0x01, 0xaa, 0xbb, 0x00, 0x00];
        let p3 = [0x04, 0x00, 0x00, 0x00];
        let cida = encode_cida_from_pidls(&[&p1, &p2, &p3]);
        let (root, children) = decode_cida_pidls(&cida).unwrap();
        assert_eq!(root, &[0u8, 0u8]);
        assert_eq!(children, vec![&p1[..], &p2[..], &p3[..]]);

        // Empty batch still carries valid count=0 and empty desktop root PIDL.
        let empty = encode_cida_from_pidls(&[]);
        let (empty_root, empty_children) = decode_cida_pidls(&empty).unwrap();
        assert_eq!(empty_root, &[0u8, 0u8]);
        assert!(empty_children.is_empty());
    }

    #[test]
    fn local_dos_wide_path_validator_rejects_unc_ads_and_relative_paths() {
        let w = |s: &str| -> Vec<u16> { s.encode_utf16().collect() };
        assert!(is_valid_local_dos_wide_path(&w(r"C:\Users\demo\file.txt")));
        assert!(is_valid_local_dos_wide_path(&w(r"d:\folder\sub\café")));
        assert!(!is_valid_local_dos_wide_path(&w(r"\\server\share\a.txt")));
        assert!(!is_valid_local_dos_wide_path(&w(r"\\?\C:\a.txt")));
        assert!(!is_valid_local_dos_wide_path(&w(r"C:\file.txt:Zone.Identifier")));
        assert!(!is_valid_local_dos_wide_path(&w(r"C:relative.txt")));
        assert!(!is_valid_local_dos_wide_path(&w(r"relative\path.txt")));
        assert!(!is_valid_local_dos_wide_path(&w(r"C:")));
        assert!(!is_valid_local_dos_wide_path(&w("")));
    }
}
