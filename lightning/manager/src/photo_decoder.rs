//! Module: lightning.manager.photo_decoder
//! Purpose: Turn photos copied in a guest into PNG for the host clipboard.
//! Created: 2026-12-24
//! Architecture: Common formats use a Rust decoder. HEIC and AVIF use the system's libheif, opened
//! at run time so a host without it only loses those two formats.
use anyhow::{bail, ensure, Context, Result};
use image::{
    codecs::png::{CompressionType, FilterType, PngEncoder},
    DynamicImage, ImageDecoder, ImageReader, Limits, RgbaImage,
};
use lightning_manager_core::transfers::{wire, PhotoDecoder};
use lightning_protocol::media;
use std::{
    ffi::{c_char, c_int, c_void, CStr},
    io::Cursor,
    ptr,
    sync::OnceLock,
};

const HEIF_LIBRARY: &CStr = c"libheif.so.1";
const HEIF_COLORSPACE_RGB: c_int = 1;
const HEIF_CHROMA_RGBA: c_int = 11;
const HEIF_CHANNEL_INTERLEAVED: c_int = 10;
const RGBA_BYTES: usize = 4;

pub struct Photos;

impl PhotoDecoder for Photos {
    fn decode_to_png(&self, bytes: &[u8]) -> Result<Vec<u8>> {
        let (photo, profile) = if media::is_isobmff_photo(bytes) {
            (heif(bytes)?, None)
        } else {
            common(bytes)?
        };
        let mut png = Vec::new();
        let mut encoder =
            PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::Adaptive);

        if let Some(profile) = profile {
            // A photo without its colour profile is still better than no photo.
            let _ = image::ImageEncoder::set_icc_profile(&mut encoder, profile);
        }
        photo.write_with_encoder(encoder)?;
        ensure!(
            png.len() <= wire::MAX_CLIPBOARD_PNG_BYTES,
            "Clipboard photo is too large"
        );
        Ok(png)
    }
}

fn common(bytes: &[u8]) -> Result<(DynamicImage, Option<Vec<u8>>)> {
    let mut limits = Limits::default();
    limits.max_alloc = Some((media::MAX_CLIPBOARD_PIXELS * RGBA_BYTES) as u64);
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    reader.limits(limits);
    let mut decoder = reader
        .into_decoder()
        .context("Clipboard photo could not be decoded")?;
    let (width, height) = decoder.dimensions();
    ensure!(
        wire::valid_image_dimensions(width, height),
        "Photo exceeds the clipboard dimensions"
    );
    let orientation = decoder.orientation()?;
    let profile = decoder.icc_profile()?;
    let mut photo = DynamicImage::from_decoder(decoder)?;
    photo.apply_orientation(orientation);
    Ok((photo, profile))
}

/// The structure libheif returns by value from fallible calls.
#[repr(C)]
struct HeifError {
    code: c_int,
    subcode: c_int,
    message: *const c_char,
}

impl HeifError {
    fn check(self) -> Result<()> {
        if self.code == 0 {
            return Ok(());
        }
        ensure!(!self.message.is_null(), "The photo could not be decoded");
        // SAFETY: libheif messages are static, terminated strings.
        bail!(
            "{}",
            unsafe { CStr::from_ptr(self.message) }.to_string_lossy()
        )
    }
}

/// The few libheif functions needed to decode one photo.
struct Heif {
    context_alloc: unsafe extern "C" fn() -> *mut c_void,
    context_free: unsafe extern "C" fn(*mut c_void),
    read: unsafe extern "C" fn(*mut c_void, *const c_void, usize, *const c_void) -> HeifError,
    primary: unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> HeifError,
    handle_free: unsafe extern "C" fn(*const c_void),
    width: unsafe extern "C" fn(*const c_void) -> c_int,
    height: unsafe extern "C" fn(*const c_void) -> c_int,
    decode: unsafe extern "C" fn(
        *const c_void,
        *mut *mut c_void,
        c_int,
        c_int,
        *const c_void,
    ) -> HeifError,
    image_free: unsafe extern "C" fn(*const c_void),
    plane: unsafe extern "C" fn(*const c_void, c_int, *mut c_int) -> *const u8,
}

impl Heif {
    fn load() -> Option<Self> {
        // SAFETY: the name is terminated, and every symbol has the signature of libheif 1.x.
        unsafe {
            let library = libc::dlopen(HEIF_LIBRARY.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);

            if library.is_null() {
                return None;
            }
            macro_rules! symbol {
                ($name:literal) => {{
                    let address = libc::dlsym(library, $name.as_ptr());

                    if address.is_null() {
                        return None;
                    }
                    std::mem::transmute::<*mut c_void, _>(address)
                }};
            }
            Some(Self {
                context_alloc: symbol!(c"heif_context_alloc"),
                context_free: symbol!(c"heif_context_free"),
                read: symbol!(c"heif_context_read_from_memory_without_copy"),
                primary: symbol!(c"heif_context_get_primary_image_handle"),
                handle_free: symbol!(c"heif_image_handle_release"),
                width: symbol!(c"heif_image_handle_get_width"),
                height: symbol!(c"heif_image_handle_get_height"),
                decode: symbol!(c"heif_decode_image"),
                image_free: symbol!(c"heif_image_release"),
                plane: symbol!(c"heif_image_get_plane_readonly"),
            })
        }
    }
}

/// Runs a cleanup function when a libheif object goes out of scope.
struct Owned<'a> {
    object: *mut c_void,
    free: &'a dyn Fn(*mut c_void),
}

impl Drop for Owned<'_> {
    fn drop(&mut self) {
        (self.free)(self.object);
    }
}

fn heif(bytes: &[u8]) -> Result<DynamicImage> {
    static LIBRARY: OnceLock<Option<Heif>> = OnceLock::new();
    let heif = LIBRARY
        .get_or_init(Heif::load)
        .as_ref()
        .context("HEIC and AVIF photos need libheif on this computer")?;
    let free_context = |object| unsafe { (heif.context_free)(object) };
    let free_handle = |object: *mut c_void| unsafe { (heif.handle_free)(object) };
    let free_image = |object: *mut c_void| unsafe { (heif.image_free)(object) };

    // SAFETY: each object is checked before use and released once, after everything made from it.
    // The input outlives the context, and rows are copied within the stride libheif reports.
    unsafe {
        let context = Owned {
            object: (heif.context_alloc)(),
            free: &free_context,
        };
        ensure!(!context.object.is_null(), "libheif has no memory");
        (heif.read)(
            context.object,
            bytes.as_ptr().cast(),
            bytes.len(),
            ptr::null(),
        )
        .check()?;
        let mut handle = ptr::null_mut();
        (heif.primary)(context.object, &mut handle).check()?;
        let handle = Owned {
            object: handle,
            free: &free_handle,
        };
        let width = u32::try_from((heif.width)(handle.object))?;
        let height = u32::try_from((heif.height)(handle.object))?;
        ensure!(
            wire::valid_image_dimensions(width, height),
            "Photo exceeds the clipboard dimensions"
        );
        let mut image = ptr::null_mut();
        (heif.decode)(
            handle.object,
            &mut image,
            HEIF_COLORSPACE_RGB,
            HEIF_CHROMA_RGBA,
            ptr::null(),
        )
        .check()?;
        let image = Owned {
            object: image,
            free: &free_image,
        };
        let mut stride = 0;
        let plane = (heif.plane)(image.object, HEIF_CHANNEL_INTERLEAVED, &mut stride);
        let row = width as usize * RGBA_BYTES;
        let stride = usize::try_from(stride)?;
        ensure!(
            !plane.is_null() && stride >= row,
            "The photo could not be decoded"
        );
        let mut pixels = Vec::with_capacity(row * height as usize);

        for line in 0..height as usize {
            pixels.extend_from_slice(std::slice::from_raw_parts(plane.add(line * stride), row));
        }
        let pixels = RgbaImage::from_raw(width, height, pixels).context("Invalid photo size")?;
        Ok(DynamicImage::ImageRgba8(pixels))
    }
}
