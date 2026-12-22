//! A single copied local photo can be presented as image pixels to the host.
use super::wire;
use std::{
    ffi::{c_void, OsString},
    fs::{self, OpenOptions},
    io::Read,
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, PathBuf},
};

#[link(name = "shell32")]
extern "system" {
    fn DragQueryFileW(drop: *mut c_void, index: u32, path: *mut u16, length: u32) -> u32;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetDriveTypeW(root: *const u16) -> u32;
}

pub(super) fn from_drop(drop: *mut c_void) -> Option<PathBuf> {
    unsafe {
        if drop.is_null() || DragQueryFileW(drop, u32::MAX, std::ptr::null_mut(), 0) != 1 {
            return None;
        }
        let size = DragQueryFileW(drop, 0, std::ptr::null_mut(), 0);
        if !(3..32768).contains(&size) {
            return None;
        }
        let mut path = vec![0; size as usize + 1];
        if DragQueryFileW(drop, 0, path.as_mut_ptr(), size + 1) != size {
            return None;
        }
        // Accept only a drive-absolute DOS path, with no device name or ADS.
        if path[0] > 127
            || !(path[0] as u8).is_ascii_alphabetic()
            || path[1] != 58
            || path[2] != 92
            || path[3..].contains(&58)
        {
            return None;
        }
        let root = [path[0], 58, 92, 0];
        if !matches!(GetDriveTypeW(root.as_ptr()), 2 | 3 | 5 | 6) {
            return None;
        }
        path.truncate(size as usize);
        let path = PathBuf::from(OsString::from_wide(&path));
        if path.components().any(|c| matches!(c, Component::ParentDir)) {
            return None;
        }
        Some(path)
    }
}

pub(super) fn read(path: &std::path::Path) -> Option<Vec<u8>> {
    // Skip filesystem junctions, cloud placeholders, symlinks and offline files.
    const UNAVAILABLE: u32 = 0x400 | 0x1000 | 0x40000 | 0x400000;
    for ancestor in path.ancestors().filter(|p| p.has_root()) {
        if fs::symlink_metadata(ancestor).ok()?.file_attributes() & UNAVAILABLE != 0 {
            return None;
        }
    }
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(0x00200000)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    let limit = wire::MAX_CLIPBOARD_PNG_BYTES as u64;
    if !meta.is_file() || meta.file_attributes() & UNAVAILABLE != 0 || meta.len() > limit {
        return None;
    }
    // Files without a normal extension can still be photos. Inspect a small
    // prefix before allocating or reading the rest of a copied file.
    let mut prefix = [0u8; 4096];
    let count = (meta.len() as usize).min(prefix.len());
    file.read_exact(&mut prefix[..count]).ok()?;
    let prefix = &prefix[..count];
    if wire::png_dimensions(prefix).is_none()
        && !wire::valid_encoded_photo(prefix)
        && !super::clipboard_image::dib_signature(prefix)
    {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    bytes.extend_from_slice(prefix);
    file.take(limit + 1 - count as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= limit as usize).then_some(bytes)
}
