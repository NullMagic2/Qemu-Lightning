//! Windows Imaging Component reads bounded in-memory photo data and writes PNG.
//! DIBV5 and PNG consumers receive the same straight-alpha pixels.
use super::wire;
use std::{ffi::c_void, io, ptr};

type Handle = *mut c_void;
type Hr = i32;
type Out = *mut Handle;
#[repr(C)]
#[derive(Copy, Clone, PartialEq)]
struct Guid(u32, u16, u16, [u8; 8]);

const CLSID_WICIMAGING_FACTORY: Guid = Guid(
    0xcacaf262,
    0x9370,
    0x4615,
    [0xa1, 0x3b, 0x9f, 0x55, 0x39, 0xda, 0x4c, 0x0a],
);
const IID_IWICIMAGING_FACTORY: Guid = Guid(
    0xec5ec8a9,
    0xc395,
    0x4314,
    [0x9c, 0x77, 0x54, 0xd7, 0xa9, 0x35, 0xff, 0x70],
);
const GUID_WICPIXEL_FORMAT32BPP_BGRA: Guid = Guid(
    0x6fddc324,
    0x4e03,
    0x4bfe,
    [0xb1, 0x85, 0x3d, 0x77, 0x76, 0x8d, 0xc9, 0x0f],
);
const GUID_WICPIXEL_FORMAT32BPP_RGBA: Guid = Guid(
    0xf5c7ad2d,
    0x6a8d,
    0x43dd,
    [0xa7, 0xa8, 0xa2, 0x99, 0x35, 0x26, 0x1a, 0xe9],
);
const GUID_CONTAINER_FORMAT_PNG: Guid = Guid(
    0x1b7cfaf4,
    0x713f,
    0x473c,
    [0xbb, 0xcd, 0x61, 0x37, 0x42, 0x5f, 0xae, 0xaf],
);
#[link(name = "windowscodecs")]
extern "system" {
    fn WICConvertBitmapSource(format: *const Guid, source: Handle, result: Out) -> Hr;
}
#[link(name = "ole32")]
extern "system" {
    fn CoCreateInstance(
        class: *const Guid,
        outer: Handle,
        context: u32,
        iid: *const Guid,
        result: Out,
    ) -> Hr;
}
#[link(name = "shlwapi")]
extern "system" {
    fn SHCreateMemStream(initial: *const u8, length: u32) -> Handle;
    fn IStream_Size(stream: Handle, size: *mut u64) -> Hr;
    fn IStream_Reset(stream: Handle) -> Hr;
    fn IStream_Read(stream: Handle, data: *mut u8, size: u32) -> Hr;
}

fn checked(hr: Hr) -> io::Result<()> {
    if hr < 0 {
        Err(io::Error::from_raw_os_error(hr))
    } else {
        Ok(())
    }
}

// The omitted vtable slots follow the SDK's wincodec.h declaration order.
#[repr(C)]
struct Unknown {
    query_add: [usize; 2],
    release: unsafe extern "system" fn(Handle) -> u32,
}
#[repr(C)]
struct Factory {
    base: Unknown,
    from_name: usize,
    decoder: unsafe extern "system" fn(Handle, Handle, *const Guid, u32, Out) -> Hr,
    from_file_info_decoder: [usize; 3],
    encoder: unsafe extern "system" fn(Handle, *const Guid, *const Guid, Out) -> Hr,
    palette_converter_scaler_clipper: [usize; 4],
    flip_rotator: unsafe extern "system" fn(Handle, Out) -> Hr,
}
#[repr(C)]
struct Decoder {
    base: Unknown,
    methods_before_get_frame: [usize; 10],
    frame: unsafe extern "system" fn(Handle, u32, Out) -> Hr,
}
#[repr(C)]
struct Source {
    base: Unknown,
    size: unsafe extern "system" fn(Handle, *mut u32, *mut u32) -> Hr,
    format_resolution_palette: [usize; 3],
    pixels: unsafe extern "system" fn(Handle, Handle, u32, u32, *mut u8) -> Hr,
}
#[repr(C)]
struct Rotator {
    source: Source,
    initialize: unsafe extern "system" fn(Handle, Handle, u32) -> Hr,
}
#[repr(C)]
struct Encoder {
    base: Unknown,
    init: unsafe extern "system" fn(Handle, Handle, u32) -> Hr,
    methods_before_new_frame: [usize; 6],
    new_frame: unsafe extern "system" fn(Handle, Out, Out) -> Hr,
    commit: unsafe extern "system" fn(Handle) -> Hr,
}
#[repr(C)]
struct Frame {
    base: Unknown,
    init: unsafe extern "system" fn(Handle, Handle) -> Hr,
    size: unsafe extern "system" fn(Handle, u32, u32) -> Hr,
    set_resolution: usize,
    format: unsafe extern "system" fn(Handle, *mut Guid) -> Hr,
    contexts_palette_thumbnail: [usize; 3],
    pixels: unsafe extern "system" fn(Handle, u32, u32, u32, *mut u8) -> Hr,
    write_source: usize,
    commit: unsafe extern "system" fn(Handle) -> Hr,
}
struct Com(Handle);
impl Com {
    fn from(raw: Handle) -> io::Result<Self> {
        if raw.is_null() {
            Err(io::Error::other("Missing imaging interface"))
        } else {
            Ok(Self(raw))
        }
    }
    fn create(call: impl FnOnce(Out) -> Hr) -> io::Result<Self> {
        let mut raw = ptr::null_mut();
        checked(call(&mut raw))?;
        Self::from(raw)
    }
    unsafe fn table<T>(&self) -> &T {
        &**self.0.cast::<*const T>()
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe {
            (self.table::<Unknown>().release)(self.0);
        }
    }
}
fn factory() -> io::Result<Com> {
    Com::create(|out| unsafe {
        CoCreateInstance(
            &CLSID_WICIMAGING_FACTORY,
            ptr::null_mut(),
            1,
            &IID_IWICIMAGING_FACTORY,
            out,
        )
    })
}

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
        unsafe {
            let factory = factory()?;
            let stream = Com::from(SHCreateMemStream(ptr::null(), 0))?;
            let encoder = Com::create(|out| {
                (factory.table::<Factory>().encoder)(
                    factory.0,
                    &GUID_CONTAINER_FORMAT_PNG,
                    ptr::null(),
                    out,
                )
            })?;
            let enc = encoder.table::<Encoder>();
            checked((enc.init)(encoder.0, stream.0, 2))?;
            let frame = Com::create(|out| (enc.new_frame)(encoder.0, out, ptr::null_mut()))?;
            let f = frame.table::<Frame>();
            checked((f.init)(frame.0, ptr::null_mut()))?;
            checked((f.size)(frame.0, self.width, self.height))?;
            let mut fmt = GUID_WICPIXEL_FORMAT32BPP_BGRA;
            checked((f.format)(frame.0, &mut fmt))?;
            if fmt == GUID_WICPIXEL_FORMAT32BPP_RGBA {
                for pixel in bytes.chunks_exact_mut(4) {
                    pixel.swap(0, 2);
                }
            } else if fmt != GUID_WICPIXEL_FORMAT32BPP_BGRA {
                return Err(wire::fail("PNG encoder lacks a straight-alpha format"));
            }
            checked((f.pixels)(
                frame.0,
                self.height,
                self.width * 4,
                bytes.len() as u32,
                bytes.as_mut_ptr(),
            ))?;
            checked((f.commit)(frame.0))?;
            checked((enc.commit)(encoder.0))?;
            let mut size = 0;
            checked(IStream_Size(stream.0, &mut size))?;
            if size > wire::MAX_CLIPBOARD_PNG_BYTES as u64 {
                return Err(wire::fail("Encoded clipboard PNG is too large"));
            }
            let mut png = vec![0; size as usize];
            checked(IStream_Reset(stream.0))?;
            checked(IStream_Read(stream.0, png.as_mut_ptr(), size as u32))?;
            Ok(png)
        }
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
    unsafe {
        let factory = factory()?;
        let stream = Com::from(SHCreateMemStream(
            encoded.as_ptr(),
            u32::try_from(encoded.len()).map_err(io::Error::other)?,
        ))?;
        let decoder = Com::create(|out| {
            (factory.table::<Factory>().decoder)(factory.0, stream.0, ptr::null(), 0, out)
        })?;
        let frame = Com::create(|out| (decoder.table::<Decoder>().frame)(decoder.0, 0, out))?;
        let (mut width, mut height) = (0, 0);
        checked((frame.table::<Source>().size)(
            frame.0,
            &mut width,
            &mut height,
        ))?;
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
            let rotator =
                Com::create(|out| (factory.table::<Factory>().flip_rotator)(factory.0, out))?;
            checked((rotator.table::<Rotator>().initialize)(
                rotator.0, frame.0, rotation,
            ))?;
            Some(rotator)
        } else {
            None
        };
        let oriented = rotator.as_ref().unwrap_or(&frame);
        checked((oriented.table::<Source>().size)(
            oriented.0,
            &mut width,
            &mut height,
        ))?;
        let mut image = Pixels::new(width, height)?;
        let source = Com::create(|out| {
            WICConvertBitmapSource(&GUID_WICPIXEL_FORMAT32BPP_BGRA, oriented.0, out)
        })?;
        let bytes = &mut image.dib[HEADER..];
        checked((source.table::<Source>().pixels)(
            source.0,
            ptr::null_mut(),
            width * 4,
            bytes.len() as u32,
            bytes.as_mut_ptr(),
        ))?;
        Ok(image)
    }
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
