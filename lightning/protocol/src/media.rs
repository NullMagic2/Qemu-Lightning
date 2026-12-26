//! Module: lightning.protocol.media
//! Purpose: Pure-Rust clipboard photo signature, PNG IEND chunk, and HEIF/AVIF ftyp validation.
//! Created: 2026-12-24
//! Architecture: Shared by host manager photo decoding, wire validation, and Windows clipboard helper.

pub const MAX_CLIPBOARD_PNG_BYTES: usize = 128 * 1024 * 1024;
pub const MAX_CLIPBOARD_IMAGE_DIMENSION: u32 = 32768;
pub const MAX_CLIPBOARD_PIXELS: usize = 128 * 1024 * 1024;

pub fn valid_image_dimensions(width: u32, height: u32) -> bool {
    (1..=MAX_CLIPBOARD_IMAGE_DIMENSION).contains(&width)
        && (1..=MAX_CLIPBOARD_IMAGE_DIMENSION).contains(&height)
        && u64::from(width) * u64::from(height) <= MAX_CLIPBOARD_PIXELS as u64
}

pub fn png_dimensions(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() > MAX_CLIPBOARD_PNG_BYTES
        || png.len() < 33
        || !png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
    {
        return None;
    }
    let width = u32::from_be_bytes(png[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(png[20..24].try_into().ok()?);
    valid_image_dimensions(width, height).then_some((width, height))
}

/// Validate a PNG header and walk its chunk stream through the terminating 0-byte `IEND` chunk,
/// returning the exact byte length of the complete PNG (trimming trailing alignment padding).
pub fn png_iend_end(png: &[u8]) -> Option<usize> {
    png_dimensions(png)?;
    let mut at = 8usize;
    while at.checked_add(12).is_some_and(|head| head <= png.len()) {
        let len = u32::from_be_bytes(png[at..at + 4].try_into().ok()?) as usize;
        let end = at.checked_add(12)?.checked_add(len)?;
        if end > png.len() {
            return None;
        }
        if &png[at + 4..at + 8] == b"IEND" {
            return (len == 0).then_some(end);
        }
        at = end;
    }
    None
}

pub fn trim_png_to_iend(png: &[u8]) -> Option<&[u8]> {
    let end = png_iend_end(png)?;
    Some(&png[..end])
}

/// Returns true when the ISO BMFF `ftyp` major brand identifies a HEIF/HEIC image
/// requiring the private libheif loader when `LIBHEIF_PLUGIN_PATH` is set.
pub fn is_heif_major_brand(bytes: &[u8]) -> bool {
    bytes.get(4..8) == Some(b"ftyp")
        && matches!(
            bytes.get(8..12),
            Some(b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1")
        )
}

/// Returns true when `bytes` begins with a bounded ISO BMFF `ftyp` box declaring a
/// supported AVIF, HEIF/HEIC, or Canon CRX still-image brand.
pub fn is_isobmff_photo(bytes: &[u8]) -> bool {
    if bytes.get(4..8) != Some(b"ftyp") {
        return false;
    }
    let size = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
    if !(16..=bytes.len()).contains(&size) {
        return false;
    }
    bytes[8..size]
        .chunks_exact(4)
        .enumerate()
        .any(|(index, brand)| {
            index != 1
                && matches!(
                    brand,
                    b"avif"
                        | b"avis"
                        | b"heic"
                        | b"heix"
                        | b"hevc"
                        | b"hevx"
                        | b"heim"
                        | b"heis"
                        | b"mif1"
                        | b"msf1"
                        | b"crx "
                )
        })
}

/// Encoded photo bytes may travel from guest to host when its WIC codec is
/// unavailable. Only recognized raster/container signatures are accepted.
pub fn valid_encoded_photo(bytes: &[u8]) -> bool {
    if bytes.len() > MAX_CLIPBOARD_PNG_BYTES {
        return false;
    }
    if bytes.get(4..8) == Some(b"ftyp") {
        return is_isobmff_photo(bytes);
    }
    bytes.starts_with(&[0xff, 0xd8, 0xff])
        || bytes.starts_with(b"BM")
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        || bytes.starts_with(b"II*\0")
        || bytes.starts_with(b"MM\0*")
        || bytes.starts_with(b"II+\0")
        || bytes.starts_with(b"MM\0+")
        || bytes.starts_with(b"IIRO")
        || bytes.starts_with(b"IIRS")
        || bytes.starts_with(b"IIU\0")
        || bytes.starts_with(b"FUJIFILMCCD-RAW ")
        || bytes.starts_with(b"\0\0\0\x0cjP  \r\n\x87\n")
        || bytes.starts_with(&[0xff, 0x4f, 0xff, 0x51])
        || bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP")
        || bytes.starts_with(&[0xff, 0x0a])
        || bytes.starts_with(b"\0\0\0\x0cJXL \r\n\x87\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_png(width: u32, height: u32) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&width.to_be_bytes());
        png.extend_from_slice(&height.to_be_bytes());
        png.extend_from_slice(&[8, 2, 0, 0, 0]);
        png.extend_from_slice(&[0; 4]); // placeholder CRC
        png.extend_from_slice(&0u32.to_be_bytes());
        png.extend_from_slice(b"IEND");
        png.extend_from_slice(&[0; 4]);
        png
    }

    #[test]
    fn png_iend_trims_trailing_padding_and_rejects_incomplete_or_overflowing_chunks() {
        let base = minimal_png(16, 8);
        assert_eq!(png_dimensions(&base), Some((16, 8)));
        assert_eq!(png_iend_end(&base), Some(base.len()));

        let mut padded = base.clone();
        padded.extend_from_slice(&[0u8; 16]);
        assert_eq!(trim_png_to_iend(&padded), Some(base.as_slice()));

        // Missing IEND fails.
        assert_eq!(png_iend_end(&base[..base.len() - 4]), None);

        // Non-zero IEND length fails.
        let mut bad_iend = base.clone();
        let iend_len_pos = base.len() - 12;
        bad_iend[iend_len_pos..iend_len_pos + 4].copy_from_slice(&1u32.to_be_bytes());
        bad_iend.push(0);
        assert_eq!(png_iend_end(&bad_iend), None);

        // Huge chunk length does not overflow.
        let mut overflow = base[..33].to_vec();
        overflow.extend_from_slice(&u32::MAX.to_be_bytes());
        overflow.extend_from_slice(b"tEXt");
        overflow.extend_from_slice(&[0; 8]);
        assert_eq!(png_iend_end(&overflow), None);
    }

    #[test]
    fn detects_heif_avif_and_raster_signatures() {
        let heic = b"\0\0\0\x18ftypheic\0\0\0\0mif1heic";
        assert!(is_heif_major_brand(heic));
        assert!(is_isobmff_photo(heic));
        assert!(valid_encoded_photo(heic));

        let avif = b"\0\0\0\x14ftypavif\0\0\0\0avif";
        assert!(!is_heif_major_brand(avif));
        assert!(is_isobmff_photo(avif));
        assert!(valid_encoded_photo(avif));

        let mp4 = b"\0\0\0\x14ftypisom\0\0\0\0mp41";
        assert!(!is_isobmff_photo(mp4));
        assert!(!valid_encoded_photo(mp4));

        assert!(valid_encoded_photo(b"\xff\xd8\xff\xe0jpeg"));
        assert!(valid_encoded_photo(b"RIFF\x10\0\0\0WEBP"));
        assert!(!valid_encoded_photo(b"plain text"));
    }
}
