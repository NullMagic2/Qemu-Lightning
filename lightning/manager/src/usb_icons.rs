//! Module: lightning.manager.usb_icons
//! Purpose: Lazy decoded PNG cache for embedded USB device artwork with graceful fallback.
//! Architecture: Build-time indexed bytes from `<repo-root>/usb-device-icons/`; decoded pixels
//! are cached on demand in a thread-local map and scaled by HexTk at logical widget size.
use crate::{
    icons::{self, Glyph, Ink},
    widgets::UiResult,
};
use hextk::{
    geometry::PixelDimensions,
    image::{Image, ImagePixels},
    png::PngDecodeOptions,
};
use std::{cell::RefCell, collections::HashMap, sync::Arc};

include!(concat!(env!("OUT_DIR"), "/usb_icons_index.rs"));

pub const UNKNOWN_ICON_PATH: &str = "generic/156-generic-usb-unknown.png";

thread_local! {
    static PIXEL_CACHE: RefCell<HashMap<&'static str, Arc<ImagePixels>>> = RefCell::default();
}

fn static_catalog_key(path: &str) -> Option<&'static str> {
    CATALOG_PATHS
        .binary_search(&path)
        .ok()
        .map(|idx| CATALOG_PATHS[idx])
}

/// Decode and cache PNG pixels for a validated catalog path.
pub fn pixels_for_path(path: &str) -> Option<Arc<ImagePixels>> {
    let key = static_catalog_key(path)?;
    if let Some(cached) = PIXEL_CACHE.with(|cache| cache.borrow().get(key).cloned()) {
        return Some(cached);
    }
    let bytes = icon_bytes(key)?;
    let decoded = ImagePixels::from_png(bytes, PngDecodeOptions::default()).ok()?;
    let arc = Arc::new(decoded);
    PIXEL_CACHE.with(|cache| {
        cache.borrow_mut().insert(key, arc.clone());
    });
    Some(arc)
}

/// Resolve pixels in strict fallback order:
/// 1) exact/resolved path, 2) generic device-kind fallback, 3) unknown (156).
pub fn resolve_pixels(preferred_path: &str, fallback_key: &str) -> Option<Arc<ImagePixels>> {
    if let Some(pixels) = pixels_for_path(preferred_path) {
        return Some(pixels);
    }
    if let Some(generic_path) = fallback_path(fallback_key) {
        if let Some(pixels) = pixels_for_path(generic_path) {
            return Some(pixels);
        }
    }
    if let Some(unknown_path) = fallback_path("unknown") {
        if let Some(pixels) = pixels_for_path(unknown_path) {
            return Some(pixels);
        }
    }
    None
}

/// Build a scaled HexTk `Image` for a USB device icon, falling back all the way
/// to the built-in symbolic `Glyph::Usb` if every PNG lookup or decode fails.
pub fn device_image(
    preferred_path: &str,
    fallback_key: &str,
    width: u32,
    height: u32,
) -> UiResult<Image> {
    if let Some(pixels) = resolve_pixels(preferred_path, fallback_key) {
        return Ok(Image::new_from_scaled_pixels(
            pixels,
            PixelDimensions::new(width, height)?,
        )?);
    }
    icons::glyph(Glyph::Usb, width.min(height), Ink::Normal)
}

/// Decode arbitrary PNG bytes with graceful fallback to generic -> unknown -> Glyph::Usb.
#[cfg(test)]
pub(crate) fn image_from_raw_bytes(
    bytes: &[u8],
    fallback_key: &str,
    width: u32,
    height: u32,
) -> UiResult<Image> {
    if let Ok(pixels) = ImagePixels::from_png(bytes, PngDecodeOptions::default()) {
        return Ok(Image::new_from_scaled_pixels(
            Arc::new(pixels),
            PixelDimensions::new(width, height)?,
        )?);
    }
    device_image("__invalid__", fallback_key, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_164_catalog_paths_and_32_fallbacks_are_indexed_and_valid() {
        assert_eq!(CATALOG_PATHS.len(), 164);
        assert_eq!(FALLBACK_KEYS.len(), 32);
        for &path in CATALOG_PATHS {
            let bytes = icon_bytes(path).unwrap_or_else(|| panic!("missing bytes for {path}"));
            assert!(
                bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
                "not a PNG header: {path}"
            );
            let pixels = pixels_for_path(path).unwrap_or_else(|| panic!("failed to decode {path}"));
            assert_eq!(pixels.dimensions().width(), 256);
            assert_eq!(pixels.dimensions().height(), 256);
        }
        for &(key, path) in FALLBACK_KEYS {
            assert_eq!(fallback_path(key), Some(path));
            assert!(pixels_for_path(path).is_some());
        }
        assert_eq!(fallback_path("unknown"), Some(UNKNOWN_ICON_PATH));
    }

    #[test]
    fn corrupt_png_and_missing_paths_fall_back_gracefully() {
        // Missing exact path falls back to generic device kind
        let img = device_image("icons/does-not-exist.png", "printer", 52, 52).unwrap();
        assert!(img.get_pixbuf().is_some());

        // Corrupt bytes fall back to generic -> unknown -> never panic or error
        let img2 = image_from_raw_bytes(b"not a valid png", "webcam", 52, 52).unwrap();
        assert!(img2.get_pixbuf().is_some());

        // Missing exact + unknown device kind falls back to unknown (156)
        let img3 = image_from_raw_bytes(b"corrupt", "nonexistent-kind", 52, 52).unwrap();
        assert!(img3.get_pixbuf().is_some());
    }
}
