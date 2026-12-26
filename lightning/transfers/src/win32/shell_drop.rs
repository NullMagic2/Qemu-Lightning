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
pub const FILE_GROUP_DESCRIPTOR_W_NAME: &str = "FileGroupDescriptorW";
pub const FILE_CONTENTS_NAME: &str = "FileContents";
pub const PREFERRED_DROP_EFFECT_NAME: &str = "Preferred DropEffect";

const FD_ATTRIBUTES: u32 = 0x0000_0004;
const FD_FILESIZE: u32 = 0x0000_0040;
const FD_PROGRESSUI: u32 = 0x0000_4000;
const FD_UNICODE: u32 = 0x8000_0000;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;

/// Win32 `FILEDESCRIPTORW` layout (592 bytes on x86_64 Windows).
#[repr(C)]
#[derive(Copy, Clone)]
pub struct FileDescriptorW {
    pub flags: u32,
    pub clsid: [u8; 16],
    pub sizel: [i32; 2],
    pub pointl: [i32; 2],
    pub attributes: u32,
    pub creation_time: [u32; 2],
    pub last_access_time: [u32; 2],
    pub last_write_time: [u32; 2],
    pub file_size_high: u32,
    pub file_size_low: u32,
    pub file_name: [u16; 260],
}

const _: () = assert!(std::mem::size_of::<FileDescriptorW>() == 592);

/// Encode a Win32 `FILEGROUPDESCRIPTORW` (`CFSTR_FILEDESCRIPTORW`) payload from
/// `(relative_path_with_slashes, is_dir, size)` entries. Setting `FD_PROGRESSUI | FD_FILESIZE`
/// instructs Windows Explorer to display its native copy progress dialog with accurate byte totals.
pub fn encode_file_group_descriptor_w<'a, I>(entries: I) -> Vec<u8>
where
    I: IntoIterator<Item = (&'a str, bool, u64)>,
{
    let items: Vec<(&'a str, bool, u64)> = entries.into_iter().collect();
    let mut out = Vec::with_capacity(4 + items.len() * std::mem::size_of::<FileDescriptorW>());
    out.extend_from_slice(&(items.len() as u32).to_le_bytes());
    for (rel_path, is_dir, size) in items {
        let mut desc = FileDescriptorW {
            flags: if is_dir {
                FD_ATTRIBUTES | FD_PROGRESSUI | FD_UNICODE
            } else {
                FD_ATTRIBUTES | FD_FILESIZE | FD_PROGRESSUI | FD_UNICODE
            },
            clsid: [0; 16],
            sizel: [0, 0],
            pointl: [0, 0],
            attributes: if is_dir {
                FILE_ATTRIBUTE_DIRECTORY
            } else {
                FILE_ATTRIBUTE_NORMAL
            },
            creation_time: [0, 0],
            last_access_time: [0, 0],
            last_write_time: [0, 0],
            file_size_high: if is_dir { 0 } else { (size >> 32) as u32 },
            file_size_low: if is_dir { 0 } else { size as u32 },
            file_name: [0; 260],
        };
        let win_path = rel_path.replace('/', "\\");
        for (slot, unit) in desc.file_name[..259].iter_mut().zip(win_path.encode_utf16()) {
            *slot = unit;
        }
        let bytes = unsafe {
            std::slice::from_raw_parts(
                (&desc as *const FileDescriptorW).cast::<u8>(),
                std::mem::size_of::<FileDescriptorW>(),
            )
        };
        out.extend_from_slice(bytes);
    }
    out
}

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

    #[test]
    fn file_group_descriptor_encodes_64bit_sizes_and_windows_separators() {
        let size_25_gib: u64 = 25 * 1024 * 1024 * 1024 + 12345;
        let bytes = encode_file_group_descriptor_w([
            ("big/folder", true, 0),
            ("big/folder/video.mkv", false, size_25_gib),
        ]);
        let item_size = std::mem::size_of::<FileDescriptorW>();
        assert_eq!(item_size, 592);
        assert_eq!(bytes.len(), 4 + 2 * item_size);
        let count = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
        assert_eq!(count, 2);

        let read_desc = |index: usize| -> FileDescriptorW {
            let start = 4 + index * item_size;
            let mut desc = unsafe { std::mem::zeroed::<FileDescriptorW>() };
            unsafe {
                std::ptr::copy_nonoverlapping(
                    bytes[start..].as_ptr(),
                    (&mut desc as *mut FileDescriptorW).cast::<u8>(),
                    item_size,
                );
            }
            desc
        };

        let dir = read_desc(0);
        assert_eq!(dir.attributes, FILE_ATTRIBUTE_DIRECTORY);
        let dir_name: String = dir
            .file_name
            .iter()
            .take_while(|&&ch| ch != 0)
            .map(|&ch| char::from_u32(ch as u32).unwrap())
            .collect();
        assert_eq!(dir_name, r"big\folder");

        let file = read_desc(1);
        assert_eq!(file.attributes, FILE_ATTRIBUTE_NORMAL);
        assert_eq!(file.flags & FD_PROGRESSUI, FD_PROGRESSUI);
        assert_eq!(
            ((file.file_size_high as u64) << 32) | file.file_size_low as u64,
            size_25_gib
        );
        let file_name: String = file
            .file_name
            .iter()
            .take_while(|&&ch| ch != 0)
            .map(|&ch| char::from_u32(ch as u32).unwrap())
            .collect();
        assert_eq!(file_name, r"big\folder\video.mkv");
    }
}
