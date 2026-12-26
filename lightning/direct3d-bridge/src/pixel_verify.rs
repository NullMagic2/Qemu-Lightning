//! Module: lightning.direct3d_bridge.pixel_verify
//! Purpose: Portable LUID parsing, PE header validation, and analytic pixel verification.
//! Created: 2026-12-25
//! Architecture: Pure target-independent Rust tested on Linux and executed in Windows
//! smoke and acceptance fixtures.

use std::{fs, io, path::Path};

use crate::win_ffi::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, LUID};

/// Parse a 16-hex-digit Windows adapter LUID (`HHHHHHHHLLLLLLLL`), rejecting zero or malformed strings.
pub fn parse_luid_hex(text: &str) -> Option<LUID> {
    if text.len() != 16 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let raw = u64::from_str_radix(text, 16).ok()?;
    if raw == 0 {
        return None;
    }
    Some(LUID {
        low_part: (raw & 0xFFFF_FFFF) as u32,
        high_part: (raw >> 32) as i32,
    })
}

/// Format a Windows adapter LUID as lowercase 16-hex-digit `HHHHHHHHLLLLLLLL`.
pub fn format_luid_hex(luid: LUID) -> String {
    format!("{:08x}{:08x}", luid.high_part as u32, luid.low_part)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PixelMismatch {
    pub x: u32,
    pub y: u32,
    pub actual: [u8; 4],
    pub expected: [u8; 4],
}

/// Analytically verify a rendered centered isosceles triangle on an RGBA8 image.
/// Pixels within `edge_margin = 3.0 / width` of any triangle edge are skipped so
/// conformant rasterizer tie-breaking rules cannot trigger false negatives.
pub fn verify_triangle_rgba8(
    bytes: &[u8],
    row_pitch: usize,
    width: u32,
    height: u32,
    half_extent: f32,
    draw_color: [u8; 4],
    background_color: [u8; 4],
) -> Result<u32, PixelMismatch> {
    let pixel_bytes = 4usize;
    let edge_margin = 3.0f32 / (width as f32);
    let mut verified = 0u32;

    for row in 0..height {
        let y = 1.0f32 - 2.0f32 * (row as f32 + 0.5f32) / (height as f32);
        let row_start = (row as usize) * row_pitch;

        for col in 0..width {
            let x = 2.0f32 * (col as f32 + 0.5f32) / (width as f32) - 1.0f32;
            let horizontal = x.abs();
            let bottom = y + half_extent;
            let side = (half_extent - y) * 0.5f32 - horizontal;

            if (bottom > -edge_margin && bottom < edge_margin)
                || (side > -edge_margin && side < edge_margin)
            {
                continue;
            }
            let expected = if bottom > 0.0 && side > 0.0 {
                draw_color
            } else {
                background_color
            };
            let offset = row_start + (col as usize) * pixel_bytes;
            let actual = [
                bytes[offset],
                bytes[offset + 1],
                bytes[offset + 2],
                bytes[offset + 3],
            ];
            if actual != expected {
                return Err(PixelMismatch {
                    x: col,
                    y: row,
                    actual,
                    expected,
                });
            }
            verified += 1;
        }
    }
    Ok(verified)
}

/// Verify every pixel in a DirectComposition surface tile filled with `(.25, .5, .75, 1.0)`.
/// Returns the count of incorrect pixels across `width * height`.
pub fn count_incorrect_dcomp_tile_pixels(
    bytes: &[u8],
    row_pitch: usize,
    width: u32,
    height: u32,
    format: u32,
) -> u32 {
    let floating = format == DXGI_FORMAT_R16G16B16A16_FLOAT;
    let channels = 4usize;
    let float_expected: [u32; 4] = [0x3400, 0x3800, 0x3a00, 0x3c00];
    let rgba_expected: [u32; 4] = [64, 128, 191, 255];
    let bgra_expected: [u32; 4] = [191, 128, 64, 255];
    let expected = if floating {
        float_expected
    } else if format == DXGI_FORMAT_B8G8R8A8_UNORM {
        bgra_expected
    } else {
        rgba_expected
    };
    let tolerance = if floating { 0i32 } else { 1i32 };
    let mut incorrect = 0u32;

    for y in 0..height as usize {
        let row = &bytes[y * row_pitch..];
        for x in 0..width as usize {
            let mut ok = true;
            for ch in 0..channels {
                let actual = if floating {
                    let off = (x * channels + ch) * 2;
                    u16::from_le_bytes([row[off], row[off + 1]]) as u32
                } else {
                    row[x * channels + ch] as u32
                };
                if (actual as i32 - expected[ch] as i32).abs() > tolerance {
                    ok = false;
                }
            }
            if !ok {
                incorrect += 1;
            }
        }
    }
    incorrect
}

/// Visual layer descriptor for `composition_visual_acceptance`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VisualLayer {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

/// Verify a captured BGRA32 window image against a stack of solid colored layers on a blue background.
/// Returns `(incorrect_count, first_mismatch)`.
pub fn verify_visual_scene_bgra(
    pixels: &[u8],
    width: u32,
    height: u32,
    layers: &[VisualLayer],
    tolerance: i32,
) -> (u32, Option<PixelMismatch>) {
    let mut incorrect = 0u32;
    let mut first = None;
    for y in 0..height {
        for x in 0..width {
            let (mut r, mut g, mut b) = (0u8, 0u8, 255u8);
            for layer in layers {
                if (x as i32) >= layer.left
                    && (x as i32) < layer.right
                    && (y as i32) >= layer.top
                    && (y as i32) < layer.bottom
                {
                    r = layer.red;
                    g = layer.green;
                    b = layer.blue;
                }
            }
            let off = ((y * width + x) * 4) as usize;
            let (ab, ag, ar) = (pixels[off], pixels[off + 1], pixels[off + 2]);
            let ok = (ar as i32 - r as i32).abs() <= tolerance
                && (ag as i32 - g as i32).abs() <= tolerance
                && (ab as i32 - b as i32).abs() <= tolerance;
            if !ok {
                if first.is_none() {
                    first = Some(PixelMismatch {
                        x,
                        y,
                        actual: [ar, ag, ab, 255],
                        expected: [r, g, b, 255],
                    });
                }
                incorrect += 1;
            }
        }
    }
    (incorrect, first)
}

/// Validate that `bytes` represent a 32-bit x86 PE image (`IMAGE_FILE_MACHINE_I386`, PE32 optional header).
pub fn validate_pe32_bytes(bytes: &[u8], label: &str) -> io::Result<()> {
    if bytes.get(..2) != Some(b"MZ") {
        return Err(io::Error::other(format!("Not a Windows executable: {label}")));
    }
    let offset_bytes: [u8; 4] = bytes
        .get(60..64)
        .ok_or_else(|| io::Error::other("Truncated DOS header"))?
        .try_into()
        .unwrap();
    let offset = u32::from_le_bytes(offset_bytes) as usize;
    if bytes.get(offset..offset + 6) != Some(&[b'P', b'E', 0, 0, 0x4c, 0x01])
        || bytes.get(offset + 24..offset + 26) != Some(&[0x0b, 0x01])
    {
        return Err(io::Error::other(format!(
            "The legacy path requires a 32-bit x86 PE: {label}"
        )));
    }
    Ok(())
}

/// Validate that `bytes` represent a 64-bit x86_64 PE image (`IMAGE_FILE_MACHINE_AMD64`, PE32+ optional header).
pub fn validate_pe64_bytes(bytes: &[u8], label: &str) -> io::Result<()> {
    if bytes.get(..2) != Some(b"MZ") {
        return Err(io::Error::other(format!("Not a Windows executable: {label}")));
    }
    let offset_bytes: [u8; 4] = bytes
        .get(60..64)
        .ok_or_else(|| io::Error::other("Truncated DOS header"))?
        .try_into()
        .unwrap();
    let offset = u32::from_le_bytes(offset_bytes) as usize;
    if bytes.get(offset..offset + 6) != Some(&[b'P', b'E', 0, 0, 0x64, 0x86])
        || bytes.get(offset + 24..offset + 26) != Some(&[0x0b, 0x02])
    {
        return Err(io::Error::other(format!(
            "Expected a 64-bit x86_64 PE: {label}"
        )));
    }
    Ok(())
}

/// Validate a 32-bit PE file on disk.
pub fn check_pe32(path: &Path) -> io::Result<()> {
    let bytes = fs::read(path)?;
    validate_pe32_bytes(&bytes, &path.display().to_string())
}

/// Validate a 64-bit PE file on disk.
pub fn check_pe64(path: &Path) -> io::Result<()> {
    let bytes = fs::read(path)?;
    validate_pe64_bytes(&bytes, &path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win_ffi::DXGI_FORMAT_R8G8B8A8_UNORM;

    #[test]
    fn parses_and_formats_luid_hex() {
        let luid = parse_luid_hex("000000010000abcd").unwrap();
        assert_eq!(luid.high_part, 1);
        assert_eq!(luid.low_part, 0x0000_abcd);
        assert_eq!(format_luid_hex(luid), "000000010000abcd");
        assert!(parse_luid_hex("0000000000000000").is_none());
        assert!(parse_luid_hex("1234").is_none());
        assert!(parse_luid_hex("000000010000abcg").is_none());
    }

    #[test]
    fn triangle_verification_accepts_analytic_image_and_catches_mismatch() {
        let (w, h) = (64u32, 64u32);
        let draw = [64, 128, 191, 255];
        let bg = [0, 0, 255, 255];
        let mut img = vec![0u8; (w * h * 4) as usize];
        for row in 0..h {
            let y = 1.0f32 - 2.0f32 * (row as f32 + 0.5) / h as f32;
            for col in 0..w {
                let x = 2.0f32 * (col as f32 + 0.5) / w as f32 - 1.0;
                let inside = (y + 0.75) > 0.0 && ((0.75 - y) * 0.5 - x.abs()) > 0.0;
                let px = if inside { draw } else { bg };
                let off = ((row * w + col) * 4) as usize;
                img[off..off + 4].copy_from_slice(&px);
            }
        }
        let verified = verify_triangle_rgba8(&img, (w * 4) as usize, w, h, 0.75, draw, bg).unwrap();
        assert!(verified > 3000);
        // Corrupt the center pixel (32, 32)
        img[((32 * w + 32) * 4) as usize] = 0;
        let err = verify_triangle_rgba8(&img, (w * 4) as usize, w, h, 0.75, draw, bg).unwrap_err();
        assert_eq!((err.x, err.y), (32, 32));
    }

    #[test]
    fn dcomp_tile_checks_rgba_bgra_and_fp16() {
        let rgba = [64u8, 128, 191, 255].repeat(4);
        assert_eq!(
            count_incorrect_dcomp_tile_pixels(&rgba, 8, 2, 2, DXGI_FORMAT_R8G8B8A8_UNORM),
            0
        );
        let bgra = [191u8, 128, 64, 255].repeat(4);
        assert_eq!(
            count_incorrect_dcomp_tile_pixels(&bgra, 8, 2, 2, DXGI_FORMAT_B8G8R8A8_UNORM),
            0
        );
        let mut fp16 = Vec::new();
        for _ in 0..4 {
            for h in [0x3400u16, 0x3800, 0x3a00, 0x3c00] {
                fp16.extend_from_slice(&h.to_le_bytes());
            }
        }
        assert_eq!(
            count_incorrect_dcomp_tile_pixels(&fp16, 16, 2, 2, DXGI_FORMAT_R16G16B16A16_FLOAT),
            0
        );
    }

    #[test]
    fn visual_scene_layer_stack_verifies_bgra_buffer() {
        let (w, h) = (16u32, 16u32);
        let mut buf = vec![0u8; (w * h * 4) as usize];
        for px in buf.chunks_exact_mut(4) {
            px.copy_from_slice(&[255, 0, 0, 255]); // blue background in BGRA
        }
        let layer = VisualLayer {
            left: 2,
            top: 2,
            right: 6,
            bottom: 6,
            red: 255,
            green: 0,
            blue: 0,
        };
        for y in 2..6 {
            for x in 2..6 {
                let off = ((y * w + x) * 4) as usize;
                buf[off..off + 4].copy_from_slice(&[0, 0, 255, 255]); // red in BGRA
            }
        }
        let (bad, first) = verify_visual_scene_bgra(&buf, w, h, &[layer], 2);
        assert_eq!(bad, 0);
        assert!(first.is_none());
    }

    #[test]
    fn pe32_and_pe64_validators_distinguish_architectures() {
        let mut pe32 = vec![0u8; 128];
        pe32[0..2].copy_from_slice(b"MZ");
        pe32[60..64].copy_from_slice(&64u32.to_le_bytes());
        pe32[64..70].copy_from_slice(&[b'P', b'E', 0, 0, 0x4c, 0x01]);
        pe32[88..90].copy_from_slice(&[0x0b, 0x01]);
        assert!(validate_pe32_bytes(&pe32, "test32").is_ok());
        assert!(validate_pe64_bytes(&pe32, "test32").is_err());

        let mut pe64 = pe32.clone();
        pe64[64..70].copy_from_slice(&[b'P', b'E', 0, 0, 0x64, 0x86]);
        pe64[88..90].copy_from_slice(&[0x0b, 0x02]);
        assert!(validate_pe64_bytes(&pe64, "test64").is_ok());
        assert!(validate_pe32_bytes(&pe64, "test64").is_err());
    }
}
