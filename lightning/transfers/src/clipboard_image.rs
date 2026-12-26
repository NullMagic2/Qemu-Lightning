//! Windows Imaging Component reads bounded in-memory photo data and writes PNG.
//! DIBV5 and PNG consumers receive the same straight-alpha pixels.
use super::{
    win32::com::wic::{Factory, MemStream, PixelOrder},
    wire,
};
use std::{
    io::{self, Read},
    path::Path,
};

const HEADER: usize = 124;
pub(super) const MAX_DIB_BYTES: usize = wire::MAX_CLIPBOARD_PIXELS * 4 + 1024 * 1024;

pub(super) struct Pixels {
    width: u32,
    height: u32,
    // Reserve the DIB header to publish decoded pixels without another frame-sized copy.
    dib: Vec<u8>,
}

impl Pixels {
    fn new(width: u32, height: u32) -> io::Result<Self> {
        if !wire::valid_image_dimensions(width, height) {
            return Err(wire::fail("Invalid photo dimensions"));
        }
        let bytes = width as usize * height as usize * 4;
        let mut dib = vec![0; HEADER + bytes];
        let fields = [
            (0, HEADER as u32),
            (4, width),
            (8, (0i32 - height as i32) as u32),
            (12, 1 | 32 << 16),
            (16, 3),
            (20, bytes as u32),
            (40, 0x00ff0000),
            (44, 0x0000ff00),
            (48, 0x000000ff),
            (52, 0xff000000),
            (56, 0x73524742),
            (108, 4),
        ];
        for (offset, value) in fields {
            dib[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        Ok(Self { width, height, dib })
    }

    pub(super) fn into_dib(self) -> Vec<u8> {
        self.dib
    }

    pub(super) fn into_png(mut self) -> io::Result<Vec<u8>> {
        let bytes = &mut self.dib[HEADER..];
        let factory = Factory::new()?;
        let stream = MemStream::new_empty()?;
        let encoder = factory.create_png_encoder(&stream)?;
        let frame = encoder.create_frame()?;
        frame.set_size(self.width, self.height)?;
        match frame.negotiate_bgra_or_rgba()? {
            PixelOrder::Rgba => {
                for pixel in bytes.chunks_exact_mut(4) {
                    pixel.swap(0, 2);
                }
            }
            PixelOrder::Bgra => {}
            PixelOrder::Unsupported => {
                return Err(wire::fail("PNG encoder lacks a straight-alpha format"));
            }
        }
        frame.write_pixels(self.height, self.width * 4, bytes)?;
        frame.commit()?;
        encoder.commit()?;
        stream.read_all(wire::MAX_CLIPBOARD_PNG_BYTES as u64)
    }
}

// TIFF orientation is in the first image file directory. JPEG embeds the
// same directory in an EXIF APP1 segment before the compressed image data.
fn tiff_orientation(tiff: &[u8]) -> Option<u16> {
    let le = match tiff.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let read16 = |pos: usize| {
        let b = tiff.get(pos..pos.checked_add(2)?)?.try_into().ok()?;
        Some(if le {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    };
    let read32 = |pos: usize| {
        let b = tiff.get(pos..pos.checked_add(4)?)?.try_into().ok()?;
        Some(if le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    };
    let directory = read32(4)? as usize;
    let count = usize::from(read16(directory)?);
    for i in 0..count {
        let entry = directory + 2 + i * 12;
        if read16(entry)? == 0x112 && read16(entry + 2)? == 3 && read32(entry + 4)? == 1 {
            return read16(entry + 8).filter(|value| (1..=8).contains(value));
        }
    }
    None
}

fn exif_orientation(encoded: &[u8]) -> Option<u16> {
    if !encoded.starts_with(&[0xff, 0xd8]) {
        return tiff_orientation(encoded);
    }
    let mut rest = &encoded[2..];
    while rest.first() == Some(&0xff) {
        rest = &rest[1..];
        while rest.first() == Some(&0xff) {
            rest = &rest[1..];
        }
        let marker = *rest.first()?;
        if matches!(marker, 0xda | 0xd9) {
            break;
        }
        if marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            rest = &rest[1..];
            continue;
        }
        let len = u16::from_be_bytes(rest.get(1..3)?.try_into().ok()?) as usize;
        if len < 2 {
            return None;
        }
        let payload = rest.get(3..len + 1)?;
        if marker == 0xe1 {
            if let Some(orientation) = payload.strip_prefix(b"Exif\0\0").and_then(tiff_orientation)
            {
                return Some(orientation);
            }
        }
        rest = &rest[len + 1..];
    }
    None
}

pub(super) fn decode(encoded: &[u8]) -> io::Result<Pixels> {
    let factory = Factory::new()?;
    let stream = MemStream::from_bytes(encoded)?;
    let decoder = factory.create_decoder(&stream)?;
    let frame = decoder.frame(0)?;
    let (width, height) = frame.size()?;
    if !wire::valid_image_dimensions(width, height) {
        return Err(wire::fail("Invalid photo dimensions"));
    }
    let rotation = match exif_orientation(encoded).unwrap_or(1) {
        2 => 8,
        3 => 2,
        4 => 16,
        5 => 1 | 8,
        6 => 1,
        7 => 3 | 8,
        8 => 3,
        _ => 0,
    };
    let rotator = if rotation != 0 {
        Some(factory.create_rotator(&frame, rotation)?)
    } else {
        None
    };
    let oriented = rotator.as_ref().unwrap_or(&frame);
    let (width, height) = oriented.size()?;
    let mut image = Pixels::new(width, height)?;
    let source = oriented.convert_to_bgra32()?;
    source.copy_pixels(width * 4, &mut image.dib[HEADER..])?;
    Ok(image)
}

fn dword(bytes: &[u8], at: usize) -> io::Result<u32> {
    bytes
        .get(at..at + 4)
        .and_then(|s| s.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or_else(|| wire::fail("Truncated DIB"))
}

fn word(bytes: &[u8], at: usize) -> io::Result<u16> {
    bytes
        .get(at..at + 2)
        .and_then(|s| s.try_into().ok())
        .map(u16::from_le_bytes)
        .ok_or_else(|| wire::fail("Truncated DIB"))
}

pub(super) fn dib_signature(bytes: &[u8]) -> bool {
    match dword(bytes, 0).ok() {
        Some(12) => {
            word(bytes, 8).ok() == Some(1)
                && matches!(word(bytes, 10).ok(), Some(1 | 4 | 8 | 16 | 24 | 32))
        }
        Some(40 | 52 | 56 | 108 | 124) => {
            word(bytes, 12).ok() == Some(1)
                && matches!(word(bytes, 14).ok(), Some(1 | 4 | 8 | 16 | 24 | 32))
        }
        _ => false,
    }
}

pub(super) fn dib_to_png(dib: &[u8]) -> io::Result<Vec<u8>> {
    let header = dword(dib, 0)? as usize;
    let (width, height, bpp, compression, colors, palette_bytes) = match header {
        12 => (
            u32::from(word(dib, 4)?),
            i32::from(word(dib, 6)?),
            word(dib, 10)?,
            0,
            0,
            3,
        ),
        40 | 52 | 56 | 108 | 124 => (
            dword(dib, 4)?,
            dword(dib, 8)? as i32,
            word(dib, 14)?,
            dword(dib, 16)?,
            dword(dib, 32)? as usize,
            4,
        ),
        _ => return Err(wire::fail("Unknown DIB header")),
    };
    if header > dib.len()
        || !wire::valid_image_dimensions(width, height.unsigned_abs())
        || !matches!(bpp, 1 | 4 | 8 | 16 | 24 | 32)
    {
        return Err(wire::fail("Invalid clipboard DIB"));
    }
    let palette = if colors == 0 && bpp <= 8 {
        1usize << bpp
    } else {
        colors
    };
    let extra_masks = if header == 40 {
        match compression {
            3 => 12,
            6 => 16,
            _ => 0,
        }
    } else {
        0
    };
    let mut offset = header
        + extra_masks
        + palette
            .checked_mul(palette_bytes)
            .ok_or_else(|| wire::fail("Invalid DIB palette"))?;
    // In a packed DIB an embedded profile may precede the pixel array. A
    // linked profile is a filename; never pass it to a decoder.
    if header == 124 {
        if dword(dib, 56)? == 0x4c494e4b {
            return Err(wire::fail("Linked DIB profile"));
        }
        let profile = dword(dib, 112)? as usize;
        let length = dword(dib, 116)? as usize;
        if profile == offset {
            offset = offset
                .checked_add(length)
                .ok_or_else(|| wire::fail("Invalid DIB profile"))?;
        }
    }
    if offset >= dib.len() {
        return Err(wire::fail("Missing DIB pixels"));
    }
    if header >= 56
        && bpp == 32
        && matches!(compression, 3 | 6)
        && dword(dib, 40)? == 0x00ff0000
        && dword(dib, 44)? == 0x0000ff00
        && dword(dib, 48)? == 0x000000ff
        && dword(dib, 52)? == 0xff000000
    {
        let stride = width as usize * 4;
        let source = dib
            .get(offset..offset + stride * height.unsigned_abs() as usize)
            .ok_or_else(|| wire::fail("Truncated DIB pixels"))?;
        let mut image = Pixels::new(width, height.unsigned_abs())?;
        for (row, destination) in image.dib[HEADER..].chunks_exact_mut(stride).enumerate() {
            let y = if height > 0 {
                height as usize - 1 - row
            } else {
                row
            };
            destination.copy_from_slice(&source[y * stride..(y + 1) * stride]);
        }
        return image.into_png();
    }
    // WIC's BMP decoder handles legacy color tables, row padding and bit masks.
    let mut bmp = Vec::with_capacity(14 + dib.len());
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&((14 + dib.len()) as u32).to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&((14 + offset) as u32).to_le_bytes());
    bmp.extend_from_slice(dib);
    decode(&bmp)?.into_png()
}

/// Inspect a local copied file's prefix and return its full bytes when it holds a bounded photo.
pub(super) fn read_photo_file(path: &Path) -> Option<Vec<u8>> {
    if wire::is_safe_local_entry(path, true).is_err() {
        return None;
    }
    let mut file = wire::open_safe_local_file(path).ok()?;
    let meta = file.metadata().ok()?;
    let limit = wire::MAX_CLIPBOARD_PNG_BYTES as u64;
    if !meta.is_file() || meta.len() > limit {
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
        && !dib_signature(prefix)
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
