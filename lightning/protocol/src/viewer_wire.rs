//! Module: lightning.protocol.viewer_wire
//! Purpose: Shared binary IPC framing between QEMU ui/lightning-viewer.c and out-of-process Rust HexTk viewer.
//! Created: 2026-12-24
//! Architecture: Fixed 16-byte header + fixed POD payloads + SCM_RIGHTS FDs for DMA-BUF/SHM scanouts,
//! GPU/ARGB cursors, frame receipts, input events, resize hints, and bidirectional Wayland DnD.

use std::io::{self, ErrorKind};

pub const VIEWER_MAGIC: u32 = 0x5756_4C51; // "QLVW" little-endian
pub const VIEWER_VERSION: u16 = 1;
pub const VIEWER_MAX_PAYLOAD: usize = 1024 * 1024;
pub const VIEWER_MAX_PLANES: usize = 4;
pub const VIEWER_MAX_FDS: usize = 4;

// QEMU -> Viewer message types
pub const MSG_HELLO: u16 = 1;
pub const MSG_SCANOUT_DMABUF: u16 = 2;
pub const MSG_SCANOUT_SHM: u16 = 3;
pub const MSG_SCANOUT_DISABLE: u16 = 4;
pub const MSG_FRAME_UPDATE: u16 = 5;
pub const MSG_CURSOR_IMAGE: u16 = 6;
pub const MSG_CURSOR_POS: u16 = 7;
pub const MSG_DRAG_OFFER: u16 = 8;

// Viewer -> QEMU message types
pub const MSG_FRAME_DONE: u16 = 101;
pub const MSG_KEY_EVENT: u16 = 102;
pub const MSG_POINTER_ABS: u16 = 103;
pub const MSG_POINTER_REL: u16 = 104;
pub const MSG_POINTER_BTN: u16 = 105;
pub const MSG_POINTER_WHEEL: u16 = 106;
pub const MSG_RESIZE_HINT: u16 = 107;
pub const MSG_DRAG_STATE: u16 = 108;

pub const HELLO_FLAG_GL: u32 = 1 << 0;
pub const HELLO_FLAG_DMABUF: u32 = 1 << 1;
/// A new hello precedes the first damaged frame after a VGA mode change.
pub const HELLO_FLAG_MODE_KNOWN: u32 = 1 << 2;
pub const HELLO_FLAG_VGA_TEXT: u32 = 1 << 3;

pub const BUTTON_LEFT: u32 = 0;
pub const BUTTON_MIDDLE: u32 = 1;
pub const BUTTON_RIGHT: u32 = 2;
pub const BUTTON_SIDE: u32 = 3;
pub const BUTTON_EXTRA: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ViewerHeader {
    pub magic: u32,
    pub version: u16,
    pub msg_type: u16,
    pub payload_len: u32,
    pub fd_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct HelloPayload {
    pub width: u32,
    pub height: u32,
    pub console_count: u32,
    pub flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ScanoutDmabufPayload {
    pub width: u32,
    pub height: u32,
    pub backing_width: u32,
    pub backing_height: u32,
    pub x: u32,
    pub y: u32,
    pub fourcc: u32,
    pub num_planes: u32,
    pub modifier: u64,
    pub y0_top: u32,
    pub _pad: u32,
    pub offsets: [u32; VIEWER_MAX_PLANES],
    pub strides: [u32; VIEWER_MAX_PLANES],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ScanoutShmPayload {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub format: u32,
    pub size: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FrameUpdatePayload {
    pub serial: u64,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CursorImagePayload {
    pub width: u32,
    pub height: u32,
    pub hot_x: u32,
    pub hot_y: u32,
    pub stride: u32,
    pub format: u32,
    pub is_dmabuf: u32,
    pub visible: u32,
    pub modifier: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CursorPosPayload {
    pub x: i32,
    pub y: i32,
    pub visible: u32,
    pub _pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FrameDonePayload {
    pub serial: u64,
    pub ok: u32,
    pub _pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct KeyEventPayload {
    pub linux_keycode: u32,
    pub down: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PointerAbsPayload {
    pub x: u32,
    pub y: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PointerRelPayload {
    pub dx: i32,
    pub dy: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PointerBtnPayload {
    pub button: u32,
    pub down: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PointerWheelPayload {
    pub axis: u32,
    pub delta: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ResizeHintPayload {
    pub width: u32,
    pub height: u32,
    pub refresh_mhz: u32,
    pub _pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DragStateHeader {
    pub armed: u32,
    pub drop_x: u32,
    pub drop_y: u32,
    pub path_bytes: u32,
}

impl ViewerHeader {
    pub const SIZE: usize = 16;

    pub fn new(msg_type: u16, payload_len: usize, fd_count: usize) -> io::Result<Self> {
        if payload_len > VIEWER_MAX_PAYLOAD || fd_count > VIEWER_MAX_FDS {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "Viewer IPC message exceeds protocol bounds",
            ));
        }
        Ok(Self {
            magic: VIEWER_MAGIC,
            version: VIEWER_VERSION,
            msg_type,
            payload_len: payload_len as u32,
            fd_count: fd_count as u32,
        })
    }

    pub fn to_bytes(self) -> [u8; Self::SIZE] {
        let mut out = [0u8; Self::SIZE];
        out[0..4].copy_from_slice(&self.magic.to_ne_bytes());
        out[4..6].copy_from_slice(&self.version.to_ne_bytes());
        out[6..8].copy_from_slice(&self.msg_type.to_ne_bytes());
        out[8..12].copy_from_slice(&self.payload_len.to_ne_bytes());
        out[12..16].copy_from_slice(&self.fd_count.to_ne_bytes());
        out
    }

    pub fn from_bytes(bytes: &[u8; Self::SIZE]) -> io::Result<Self> {
        let hdr = Self {
            magic: u32::from_ne_bytes(bytes[0..4].try_into().unwrap()),
            version: u16::from_ne_bytes(bytes[4..6].try_into().unwrap()),
            msg_type: u16::from_ne_bytes(bytes[6..8].try_into().unwrap()),
            payload_len: u32::from_ne_bytes(bytes[8..12].try_into().unwrap()),
            fd_count: u32::from_ne_bytes(bytes[12..16].try_into().unwrap()),
        };
        if hdr.magic != VIEWER_MAGIC || hdr.version != VIEWER_VERSION {
            return Err(io::Error::new(ErrorKind::InvalidData, "Invalid viewer IPC header"));
        }
        if hdr.payload_len as usize > VIEWER_MAX_PAYLOAD || hdr.fd_count as usize > VIEWER_MAX_FDS {
            return Err(io::Error::new(ErrorKind::InvalidData, "Oversized viewer IPC frame"));
        }
        Ok(hdr)
    }
}

/// Convert any `#[repr(C)]` Copy POD payload struct into raw native-endian bytes.
pub fn pod_to_bytes<T: Copy>(value: &T) -> Vec<u8> {
    let slice = unsafe {
        std::slice::from_raw_parts(value as *const T as *const u8, std::mem::size_of::<T>())
    };
    slice.to_vec()
}

/// Decode a `#[repr(C)]` Copy POD struct from exact-length native-endian bytes.
pub fn pod_from_bytes<T: Copy + Default>(bytes: &[u8]) -> io::Result<T> {
    if bytes.len() != std::mem::size_of::<T>() {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "Unexpected viewer IPC payload length",
        ));
    }
    let mut value = T::default();
    unsafe {
        std::ptr::copy_nonoverlapping(
            bytes.as_ptr(),
            &mut value as *mut T as *mut u8,
            std::mem::size_of::<T>(),
        );
    }
    Ok(value)
}

/// Encode NUL-separated UTF-8 absolute POSIX paths into a drag payload buffer.
pub fn encode_nul_paths(paths: &[String]) -> Vec<u8> {
    let mut out = Vec::new();
    for path in paths {
        if !path.is_empty() && !path.contains('\0') {
            out.extend_from_slice(path.as_bytes());
            out.push(0);
        }
    }
    out
}

/// Decode NUL-separated UTF-8 POSIX paths from a drag payload buffer.
pub fn decode_nul_paths(raw: &[u8]) -> Vec<String> {
    raw.split(|&b| b == 0)
        .filter(|part| !part.is_empty())
        .filter_map(|part| std::str::from_utf8(part).ok())
        .filter(|s| s.starts_with('/'))
        .map(str::to_owned)
        .collect()
}

/// Encode a `MSG_DRAG_STATE` payload (header + NUL-separated paths).
pub fn encode_drag_state(armed: bool, drop_x: u32, drop_y: u32, paths: &[String]) -> Vec<u8> {
    let path_bytes = encode_nul_paths(paths);
    let hdr = DragStateHeader {
        armed: u32::from(armed),
        drop_x,
        drop_y,
        path_bytes: path_bytes.len() as u32,
    };
    let mut out = pod_to_bytes(&hdr);
    out.extend_from_slice(&path_bytes);
    out
}

/// Decode a `MSG_DRAG_STATE` payload.
pub fn decode_drag_state(raw: &[u8]) -> io::Result<(bool, u32, u32, Vec<String>)> {
    let hdr_len = std::mem::size_of::<DragStateHeader>();
    if raw.len() < hdr_len {
        return Err(io::Error::new(ErrorKind::InvalidData, "Truncated drag state header"));
    }
    let hdr: DragStateHeader = pod_from_bytes(&raw[..hdr_len])?;
    let tail = &raw[hdr_len..];
    if tail.len() != hdr.path_bytes as usize {
        return Err(io::Error::new(ErrorKind::InvalidData, "Mismatched drag state path length"));
    }
    Ok((hdr.armed != 0, hdr.drop_x, hdr.drop_y, decode_nul_paths(tail)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_and_pod_round_trip_and_bounds_check() {
        let hdr = ViewerHeader::new(MSG_SCANOUT_DMABUF, std::mem::size_of::<ScanoutDmabufPayload>(), 2).unwrap();
        let decoded = ViewerHeader::from_bytes(&hdr.to_bytes()).unwrap();
        assert_eq!(decoded, hdr);
        assert!(ViewerHeader::new(MSG_HELLO, VIEWER_MAX_PAYLOAD + 1, 0).is_err());
        assert!(ViewerHeader::new(MSG_SCANOUT_DMABUF, 0, VIEWER_MAX_FDS + 1).is_err());

        let dmabuf = ScanoutDmabufPayload {
            width: 1920,
            height: 1080,
            backing_width: 1920,
            backing_height: 1080,
            x: 0,
            y: 0,
            fourcc: 0x3432_5258,
            num_planes: 1,
            modifier: 0x0100_0000_0000_0001,
            y0_top: 1,
            _pad: 0,
            offsets: [0, 0, 0, 0],
            strides: [1920 * 4, 0, 0, 0],
        };
        assert_eq!(pod_from_bytes::<ScanoutDmabufPayload>(&pod_to_bytes(&dmabuf)).unwrap(), dmabuf);
    }

    #[test]
    fn drag_state_encodes_and_decodes_unicode_paths() {
        let paths = vec!["/tmp/Folder A/doc 1.txt".into(), "/tmp/café.png".into()];
        let encoded = encode_drag_state(true, 1234, 5678, &paths);
        let (armed, x, y, decoded) = decode_drag_state(&encoded).unwrap();
        assert!(armed);
        assert_eq!((x, y), (1234, 5678));
        assert_eq!(decoded, paths);
    }
}
