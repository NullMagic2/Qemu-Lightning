//! Import a local image into a bounded, self-contained PNG. The source file is never modified.
use super::{read_file, save_file, UiResult, UsbArtwork};
use hextk::{
    geometry::PixelDimensions,
    image::{Image, ImagePixels},
    png::PngDecodeOptions,
};
use image::{ImageDecoder, ImageFormat, ImageReader, Limits};
use std::{
    fs,
    io::{self, Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

const SIDE: u32 = 256;
const MAX_BYTES: u64 = 16 * 1024 * 1024;

pub(super) fn import(path: &Path) -> UiResult<UsbArtwork> {
    let file = fs::File::open(path)?;
    let mut bytes = Vec::new();
    if !file.metadata()?.is_file()
        || file.take(MAX_BYTES + 1).read_to_end(&mut bytes)? as u64 > MAX_BYTES
    {
        return Err("Invalid image size".into());
    }
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    if !matches!(
        reader.format(),
        Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP)
    ) {
        return Err("Unsupported image".into());
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut decoded = image::DynamicImage::from_decoder(decoder)?;
    decoded.apply_orientation(orientation);
    let icon = decoded
        .resize(SIDE, SIDE, image::imageops::FilterType::Lanczos3)
        .into_rgba8();
    let mut square = image::RgbaImage::new(SIDE, SIDE);
    image::imageops::overlay(
        &mut square,
        &icon,
        ((SIDE - icon.width()) / 2).into(),
        ((SIDE - icon.height()) / 2).into(),
    );
    let mut png = Cursor::new(Vec::new());
    square.write_to(&mut png, ImageFormat::Png)?;
    let bytes = png.into_inner();
    pixels(&bytes)?;
    Ok(UsbArtwork::Custom(bytes.into()))
}

fn pixels(bytes: &[u8]) -> UiResult<ImagePixels> {
    Ok(ImagePixels::from_png(
        bytes,
        PngDecodeOptions {
            max_bytes: 512 * 1024,
            max_decoded_bytes: 1024 * 1024,
            ..PngDecodeOptions::pixbuf()
        },
    )?)
}

pub(super) fn render(art: &UsbArtwork, fallback: &str, side: u32) -> UiResult<Image> {
    match art {
        UsbArtwork::Catalog(path) => crate::usb_icons::device_image(path, fallback, side, side),
        UsbArtwork::Custom(bytes) => Ok(Image::new_from_scaled_pixels(
            Arc::new(pixels(bytes)?),
            PixelDimensions::new(side, side)?,
        )?),
    }
}

// Never interpret an arbitrary path from the settings file as a user image.
fn managed(config: &Path, value: &str) -> Option<PathBuf> {
    let id = Uuid::parse_str(value.strip_prefix("custom:")?).ok()?;
    Some(config.parent()?.join("usb-icons").join(format!("{id}.png")))
}

pub(super) fn load(config: &Path, value: &str) -> Option<UsbArtwork> {
    if let Some(path) = managed(config, value) {
        let mut data = Vec::new();
        fs::File::open(path)
            .ok()?
            .take(512 * 1024 + 1)
            .read_to_end(&mut data)
            .ok()?;
        pixels(&data).ok()?;
        return Some(UsbArtwork::Custom(data.into()));
    }
    crate::usb_icons::CATALOG_PATHS
        .iter()
        .copied()
        .find(|p| *p == value)
        .map(UsbArtwork::Catalog)
}

pub(super) fn persist(config: &Path, key: &str, choice: Option<&UsbArtwork>) -> io::Result<()> {
    let entries = read_file(config)?;
    let previous = entries
        .get(key)
        .filter(|old| !entries.iter().any(|(other, v)| other != key && v == *old))
        .and_then(|v| managed(config, v));
    let id = format!("custom:{}", Uuid::new_v4());
    let mut created = None;
    let value = match choice {
        None => None,
        Some(UsbArtwork::Catalog(path)) => Some(*path),
        Some(UsbArtwork::Custom(png)) => {
            let path = managed(config, &id).unwrap();
            fs::create_dir_all(path.parent().unwrap())?;
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut f = options.open(&path)?;
            if let Err(e) = f.write_all(png).and_then(|_| f.sync_all()) {
                let _ = fs::remove_file(path);
                return Err(e);
            }
            created = Some(path);
            Some(id.as_str())
        }
    };
    let result = save_file(config, key, value);
    if let Some(unused) = if result.is_ok() { previous } else { created } {
        let _ = fs::remove_file(unused);
    }
    result
}
