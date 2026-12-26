//! Module: lightning.contracts.scanout
//! Purpose: Define bounded CPU/GPU display registers, CVT timings, and cursor conversion.
//! Created: 2026-10-10
//! Architecture: QEMU snapshots pending MMIO values on PRESENT. `#![no_std]` Rust validates
//! scanout geometry and converts cursor bitmaps; C owns console surface handles only.

pub const MAGIC: u32 = u32::from_le_bytes(*b"QLDS");
pub const VERSION: u32 = 1;
pub const BASE: u32 = 0x300;
pub const REGISTER_BYTES: u32 = 4;
pub const REG_MAGIC: u32 = BASE;
pub const REG_VERSION: u32 = REG_MAGIC + REGISTER_BYTES;
pub const REG_WIDTH: u32 = REG_VERSION + REGISTER_BYTES;
pub const REG_HEIGHT: u32 = REG_WIDTH + REGISTER_BYTES;
pub const REG_STRIDE: u32 = REG_HEIGHT + REGISTER_BYTES;
pub const REG_OFFSET: u32 = REG_STRIDE + REGISTER_BYTES;
pub const REG_COMMAND: u32 = REG_OFFSET + REGISTER_BYTES;
pub const REG_STATUS: u32 = REG_COMMAND + REGISTER_BYTES;
pub const REG_CAPABILITIES: u32 = REG_STATUS + REGISTER_BYTES;
pub const REG_RESOURCE_LO: u32 = REG_CAPABILITIES + REGISTER_BYTES;
pub const REG_RESOURCE_HI: u32 = REG_RESOURCE_LO + REGISTER_BYTES;
pub const REG_IRQ: u32 = REG_RESOURCE_HI + REGISTER_BYTES;
pub const REG_IRQ_ENABLE: u32 = REG_IRQ + REGISTER_BYTES;
pub const REG_CURSOR_WIDTH: u32 = REG_IRQ_ENABLE + REGISTER_BYTES;
pub const REG_CURSOR_HEIGHT: u32 = REG_CURSOR_WIDTH + REGISTER_BYTES;
pub const REG_CURSOR_PITCH: u32 = REG_CURSOR_HEIGHT + REGISTER_BYTES;
pub const REG_CURSOR_HOT_X: u32 = REG_CURSOR_PITCH + REGISTER_BYTES;
pub const REG_CURSOR_HOT_Y: u32 = REG_CURSOR_HOT_X + REGISTER_BYTES;
pub const REG_CURSOR_FORMAT: u32 = REG_CURSOR_HOT_Y + REGISTER_BYTES;
pub const REG_CURSOR_COMMAND: u32 = REG_CURSOR_FORMAT + REGISTER_BYTES;
pub const REG_CURSOR_STATUS: u32 = REG_CURSOR_COMMAND + REGISTER_BYTES;
pub const REG_CURSOR_POSITION: u32 = REG_CURSOR_STATUS + REGISTER_BYTES;
pub const END: u32 = REG_CURSOR_POSITION + REGISTER_BYTES;

pub const POST_BASE: u32 = 0x3c0;
pub const REG_POST_COMMAND: u32 = POST_BASE;
pub const REG_POST_STATUS: u32 = REG_POST_COMMAND + REGISTER_BYTES;
pub const REG_POST_WIDTH: u32 = REG_POST_STATUS + REGISTER_BYTES;
pub const REG_POST_HEIGHT: u32 = REG_POST_WIDTH + REGISTER_BYTES;
pub const POST_END: u32 = REG_POST_HEIGHT + REGISTER_BYTES;

pub const GPU_IMAGE: u32 = 1;
pub const GPU_INTERRUPT: u32 = 1 << 1;
pub const CURSOR_PLANE: u32 = 1 << 2;
pub const S3_PRESERVE: u32 = 1 << 3;
pub const POST_LINEAR: u32 = 1 << 4;

pub const POST_CAPTURE: u32 = 1;
pub const POST_CANCEL: u32 = 2;
pub const POST_CLEAR: u32 = 3;
pub const POST_TAKEOVER: u32 = 4;

pub const POST_IDLE: u32 = 0;
pub const POST_QUEUED: u32 = 1;
pub const POST_READY: u32 = 2;
pub const POST_RETRY: u32 = 3;
pub const POST_UNAVAILABLE: u32 = 4;
pub const POST_CLEARED: u32 = 5;

pub const CURSOR_HIDE: u32 = 0;
pub const CURSOR_DEFINE: u32 = 1;
pub const CURSOR_MONOCHROME: u32 = 1;
pub const CURSOR_COLOR: u32 = 2;
pub const CURSOR_MASKED_COLOR: u32 = 3;
pub const CURSOR_XOR_ALPHA: u32 = 0x80;
pub const CURSOR_SHAPE_OFFSET: u32 = 0x1000;
pub const CURSOR_SHAPE_BYTES: u32 = 0x3000;
pub const CURSOR_PITCH_ALIGN: u32 = REGISTER_BYTES;
pub const CURSOR_MAX_DIMENSION: u32 = 48;
pub const CURSOR_MONOCHROME_PLANES: u32 = 2;
pub const BITS_PER_BYTE: u32 = 8;
pub const CURSOR_POSITION_SHIFT: u32 = 16;
pub const CURSOR_POSITION_MASK: u32 = (1 << CURSOR_POSITION_SHIFT) - 1;

pub const GPU_COMPLETED: u32 = 1;
pub const DISABLE: u32 = 0;
pub const PRESENT: u32 = 1;
pub const IDLE: u32 = 0;
pub const ACTIVE: u32 = 1;
pub const INVALID: u32 = 2;
pub const PENDING: u32 = 3;
pub const PIXEL_BYTES: u32 = 4;
pub const MAX_DIMENSION: u32 = 4096;

const _: () = assert!(
    CURSOR_MAX_DIMENSION * CURSOR_MAX_DIMENSION * PIXEL_BYTES <= CURSOR_SHAPE_BYTES
        && END <= CURSOR_SHAPE_OFFSET
        && POST_END <= CURSOR_SHAPE_OFFSET
);

pub const MODES: [(u32, u32); 4] = [(1280, 720), (1920, 1080), (1600, 900), (1024, 768)];
pub const MODE_COUNT: u32 = MODES.len() as u32;
pub const MODE_REFRESH_HZ: u32 = 60;

/// Video timing of one mode: VESA CVT reduced blanking (version 1).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Timing {
    pub width: u32,
    pub height: u32,
    pub h_front: u32,
    pub h_sync: u32,
    pub h_total: u32,
    pub v_front: u32,
    pub v_sync: u32,
    pub v_total: u32,
    /// Pixel clock in the 10 kHz units of EDID detailed timings.
    pub clock_10khz: u32,
}

pub const HZ_PER_10KHZ: u32 = 10_000;
const RB_H_BLANK: u32 = 160;
const RB_H_FRONT: u32 = 48;
const RB_H_SYNC: u32 = 32;
const RB_V_FRONT: u32 = 3;
const RB_V_BACK_MIN: u32 = 6;
const RB_MIN_VBLANK_US: u32 = 460;
const US_PER_SECOND: u32 = 1_000_000;
const V_SYNC_4_3: u32 = 4;
const V_SYNC_WIDE: u32 = 5;
const ASPECT_4: u32 = 4;
const ASPECT_3: u32 = 3;

pub const fn timing(width: u32, height: u32) -> Timing {
    let v_sync = if width * ASPECT_3 == height * ASPECT_4 {
        V_SYNC_4_3
    } else {
        V_SYNC_WIDE
    };
    let blank_us_hz = RB_MIN_VBLANK_US * MODE_REFRESH_HZ;
    let mut v_blank = (height * blank_us_hz).div_ceil(US_PER_SECOND - blank_us_hz);
    if v_blank < RB_V_FRONT + v_sync + RB_V_BACK_MIN {
        v_blank = RB_V_FRONT + v_sync + RB_V_BACK_MIN;
    }
    let h_total = width + RB_H_BLANK;
    let v_total = height + v_blank;
    let clock = h_total as u64 * v_total as u64 * MODE_REFRESH_HZ as u64;
    Timing {
        width,
        height,
        h_front: RB_H_FRONT,
        h_sync: RB_H_SYNC,
        h_total,
        v_front: RB_V_FRONT,
        v_sync,
        v_total,
        clock_10khz: clock.div_ceil(HZ_PER_10KHZ as u64) as u32,
    }
}

const MODE_NAMES: [[&str; 5]; MODES.len()] = [
    [
        "MODE_0_WIDTH",
        "MODE_0_HEIGHT",
        "MODE_0_TOTAL_WIDTH",
        "MODE_0_TOTAL_HEIGHT",
        "MODE_0_CLOCK_10KHZ",
    ],
    [
        "MODE_1_WIDTH",
        "MODE_1_HEIGHT",
        "MODE_1_TOTAL_WIDTH",
        "MODE_1_TOTAL_HEIGHT",
        "MODE_1_CLOCK_10KHZ",
    ],
    [
        "MODE_2_WIDTH",
        "MODE_2_HEIGHT",
        "MODE_2_TOTAL_WIDTH",
        "MODE_2_TOTAL_HEIGHT",
        "MODE_2_CLOCK_10KHZ",
    ],
    [
        "MODE_3_WIDTH",
        "MODE_3_HEIGHT",
        "MODE_3_TOTAL_WIDTH",
        "MODE_3_TOTAL_HEIGHT",
        "MODE_3_CLOCK_10KHZ",
    ],
];

/// Vertical-blank period in the 100 ns units of Windows kernel timers.
pub const VBLANK_PERIOD_100NS: u32 = 10_000_000 / MODE_REFRESH_HZ;
pub const COLOR_BITS: u32 = 8;
pub const TARGET_ID: u32 = 0;
pub const SOURCE_ID: u32 = 0;

/// Single linear 32-bpp scanout geometry validator shared by QEMU CPU/POST/DMA-BUF
/// presentation and Venus `REGISTER_SCANOUT` packet checks.
pub const fn valid_geometry_bounded(
    width: u32,
    height: u32,
    stride: u32,
    offset: u32,
    capacity: u64,
    max_dimension: u32,
) -> bool {
    if width == 0
        || height == 0
        || width > max_dimension
        || height > max_dimension
        || stride % PIXEL_BYTES != 0
        || offset % PIXEL_BYTES != 0
    {
        return false;
    }
    let row_bytes = width as u64 * PIXEL_BYTES as u64;
    let end = offset as u64 + (height - 1) as u64 * stride as u64 + row_bytes;
    stride as u64 >= row_bytes && end <= capacity
}

pub const fn valid_geometry(
    width: u32,
    height: u32,
    stride: u32,
    offset: u32,
    capacity: u64,
) -> bool {
    valid_geometry_bounded(width, height, stride, offset, capacity, MAX_DIMENSION)
}

/// Bytes of the BAR0 cursor shape window occupied by a valid cursor geometry.
pub fn cursor_shape_bytes(format: u32, width: u32, height: u32, pitch: u32) -> Option<usize> {
    if !(1..=CURSOR_MAX_DIMENSION).contains(&width)
        || !(1..=CURSOR_MAX_DIMENSION).contains(&height)
    {
        return None;
    }
    let (row_bytes, planes) = match format {
        CURSOR_MONOCHROME => (width.div_ceil(BITS_PER_BYTE), CURSOR_MONOCHROME_PLANES),
        CURSOR_COLOR | CURSOR_MASKED_COLOR => (width * PIXEL_BYTES, 1),
        _ => return None,
    };
    let valid = pitch >= row_bytes
        && pitch % CURSOR_PITCH_ALIGN == 0
        && u64::from(pitch) * u64::from(height) * u64::from(planes)
            <= u64::from(CURSOR_SHAPE_BYTES);
    valid.then(|| (pitch * height * planes) as usize)
}

const OPAQUE: u32 = 0xff00_0000;
const WHITE: u32 = 0xffff_ffff;
const TRANSPARENT: u32 = 0;
const INVERTED: u32 = 0x8000_0000;
const RGB_MASK: u32 = !OPAQUE;
const ALPHA_SHIFT: u32 = 24;

fn outline_inverted(pixels: &mut [u32], width: usize) {
    let height = pixels.len() / width;
    for y in 0..height {
        for x in 0..width {
            let index = y * width + x;
            let marked = |i: usize| pixels[i] == INVERTED;
            if pixels[index] == TRANSPARENT
                && ((x > 0 && marked(index - 1))
                    || (x + 1 < width && marked(index + 1))
                    || (y > 0 && marked(index - width))
                    || (y + 1 < height && marked(index + width)))
            {
                pixels[index] = OPAQUE;
            }
        }
    }
    for pixel in pixels.iter_mut().filter(|pixel| **pixel == INVERTED) {
        *pixel = WHITE;
    }
}

/// Safe slice-based cursor shape validator and `0xAARRGGBB` converter.
pub fn convert_cursor(
    format: u32,
    width: u32,
    height: u32,
    pitch: u32,
    hot_x: u32,
    hot_y: u32,
    shape: &[u8],
    pixels: &mut [u32],
) -> bool {
    let Some(needed) = cursor_shape_bytes(format, width, height, pitch) else {
        return false;
    };
    let (width, height, pitch) = (width as usize, height as usize, pitch as usize);
    if hot_x as usize >= width
        || hot_y as usize >= height
        || shape.len() < needed
        || pixels.len() != width * height
    {
        return false;
    }
    let shape = &shape[..needed];
    let mut inverted = false;

    for y in 0..height {
        for x in 0..width {
            let pixel = &mut pixels[y * width + x];
            if format == CURSOR_MONOCHROME {
                let byte = y * pitch + x / BITS_PER_BYTE as usize;
                let bit = 0x80u8 >> (x % BITS_PER_BYTE as usize);
                let and = shape[byte] & bit != 0;
                let xor = shape[height * pitch + byte] & bit != 0;
                *pixel = match (and, xor) {
                    (false, false) => OPAQUE,
                    (false, true) => WHITE,
                    (true, false) => TRANSPARENT,
                    (true, true) => INVERTED,
                };
            } else {
                let start = y * pitch + x * PIXEL_BYTES as usize;
                let mut bytes = [0; PIXEL_BYTES as usize];
                bytes.copy_from_slice(&shape[start..start + PIXEL_BYTES as usize]);
                let value = u32::from_le_bytes(bytes);
                *pixel = if format == CURSOR_COLOR {
                    value
                } else if value >> ALPHA_SHIFT < CURSOR_XOR_ALPHA {
                    OPAQUE | (value & RGB_MASK)
                } else if value & RGB_MASK == 0 {
                    TRANSPARENT
                } else {
                    INVERTED
                };
            }
            inverted |= format != CURSOR_COLOR && *pixel == INVERTED;
        }
    }
    if inverted {
        outline_inverted(pixels, width);
    }
    true
}

/// Emit the register contract for QEMU and the Windows miniport.
pub fn visit(mut output: impl FnMut(&str, u64)) {
    for ((width, height), names) in MODES.iter().zip(MODE_NAMES) {
        let t = timing(*width, *height);
        for (name, value) in
            names
                .iter()
                .zip([t.width, t.height, t.h_total, t.v_total, t.clock_10khz])
        {
            output(name, u64::from(value));
        }
    }
    for (name, value) in [
        ("HZ_PER_10KHZ", HZ_PER_10KHZ),
        ("MODE_COUNT", MODE_COUNT),
        ("MODE_REFRESH_HZ", MODE_REFRESH_HZ),
        ("VBLANK_PERIOD_100NS", VBLANK_PERIOD_100NS),
        ("COLOR_BITS", COLOR_BITS),
        ("TARGET_ID", TARGET_ID),
        ("SOURCE_ID", SOURCE_ID),
        ("MAGIC", MAGIC),
        ("VERSION", VERSION),
        ("BASE", BASE),
        ("END", END),
        ("REGISTER_BYTES", REGISTER_BYTES),
        ("REG_MAGIC", REG_MAGIC),
        ("REG_VERSION", REG_VERSION),
        ("REG_WIDTH", REG_WIDTH),
        ("REG_HEIGHT", REG_HEIGHT),
        ("REG_STRIDE", REG_STRIDE),
        ("REG_OFFSET", REG_OFFSET),
        ("REG_COMMAND", REG_COMMAND),
        ("REG_STATUS", REG_STATUS),
        ("REG_CAPABILITIES", REG_CAPABILITIES),
        ("REG_RESOURCE_LO", REG_RESOURCE_LO),
        ("REG_RESOURCE_HI", REG_RESOURCE_HI),
        ("GPU_IMAGE", GPU_IMAGE),
        ("GPU_INTERRUPT", GPU_INTERRUPT),
        ("GPU_COMPLETED", GPU_COMPLETED),
        ("REG_IRQ", REG_IRQ),
        ("REG_IRQ_ENABLE", REG_IRQ_ENABLE),
        ("REG_CURSOR_WIDTH", REG_CURSOR_WIDTH),
        ("REG_CURSOR_HEIGHT", REG_CURSOR_HEIGHT),
        ("REG_CURSOR_PITCH", REG_CURSOR_PITCH),
        ("REG_CURSOR_HOT_X", REG_CURSOR_HOT_X),
        ("REG_CURSOR_HOT_Y", REG_CURSOR_HOT_Y),
        ("REG_CURSOR_FORMAT", REG_CURSOR_FORMAT),
        ("REG_CURSOR_COMMAND", REG_CURSOR_COMMAND),
        ("REG_CURSOR_STATUS", REG_CURSOR_STATUS),
        ("REG_CURSOR_POSITION", REG_CURSOR_POSITION),
        ("CURSOR_PLANE", CURSOR_PLANE),
        ("S3_PRESERVE", S3_PRESERVE),
        ("POST_BASE", POST_BASE),
        ("POST_END", POST_END),
        ("REG_POST_COMMAND", REG_POST_COMMAND),
        ("REG_POST_STATUS", REG_POST_STATUS),
        ("REG_POST_WIDTH", REG_POST_WIDTH),
        ("REG_POST_HEIGHT", REG_POST_HEIGHT),
        ("POST_LINEAR", POST_LINEAR),
        ("POST_CAPTURE", POST_CAPTURE),
        ("POST_CANCEL", POST_CANCEL),
        ("POST_CLEAR", POST_CLEAR),
        ("POST_TAKEOVER", POST_TAKEOVER),
        ("POST_IDLE", POST_IDLE),
        ("POST_QUEUED", POST_QUEUED),
        ("POST_READY", POST_READY),
        ("POST_RETRY", POST_RETRY),
        ("POST_UNAVAILABLE", POST_UNAVAILABLE),
        ("POST_CLEARED", POST_CLEARED),
        ("CURSOR_HIDE", CURSOR_HIDE),
        ("CURSOR_DEFINE", CURSOR_DEFINE),
        ("CURSOR_MONOCHROME", CURSOR_MONOCHROME),
        ("CURSOR_COLOR", CURSOR_COLOR),
        ("CURSOR_MASKED_COLOR", CURSOR_MASKED_COLOR),
        ("CURSOR_XOR_ALPHA", CURSOR_XOR_ALPHA),
        ("CURSOR_SHAPE_OFFSET", CURSOR_SHAPE_OFFSET),
        ("CURSOR_SHAPE_BYTES", CURSOR_SHAPE_BYTES),
        ("CURSOR_PITCH_ALIGN", CURSOR_PITCH_ALIGN),
        ("CURSOR_MAX_DIMENSION", CURSOR_MAX_DIMENSION),
        ("CURSOR_MONOCHROME_PLANES", CURSOR_MONOCHROME_PLANES),
        ("BITS_PER_BYTE", BITS_PER_BYTE),
        ("CURSOR_POSITION_SHIFT", CURSOR_POSITION_SHIFT),
        ("CURSOR_POSITION_MASK", CURSOR_POSITION_MASK),
        ("DISABLE", DISABLE),
        ("PRESENT", PRESENT),
        ("IDLE", IDLE),
        ("ACTIVE", ACTIVE),
        ("INVALID", INVALID),
        ("PENDING", PENDING),
        ("PIXEL_BYTES", PIXEL_BYTES),
        ("MAX_DIMENSION", MAX_DIMENSION),
    ] {
        output(name, u64::from(value));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffi::lightning_cursor_convert;

    const WIDTH: u32 = 1920;
    const HEIGHT: u32 = 1080;
    const PITCH: u32 = WIDTH * PIXEL_BYTES;
    const OFFSET: u32 = 4096;
    const END_OF_FRAME: u64 = OFFSET as u64 + PITCH as u64 * HEIGHT as u64;
    const CURSOR_PITCH: u32 = CURSOR_PITCH_ALIGN;
    const RED: u32 = 0x00ff_0000;
    const HALF_GREEN: u32 = 0x8000_ff00;

    #[test]
    fn exact_end_and_padded_last_row() {
        assert!(valid_geometry(1, 1, PIXEL_BYTES, 0, u64::from(PIXEL_BYTES)));
        assert!(valid_geometry(WIDTH, HEIGHT, PITCH, OFFSET, END_OF_FRAME));
        assert!(!valid_geometry(
            WIDTH,
            HEIGHT,
            PITCH,
            OFFSET,
            END_OF_FRAME - 1
        ));
        let padded_pitch = PITCH + PIXEL_BYTES;
        let padded_end = END_OF_FRAME + u64::from(HEIGHT - 1) * u64::from(PIXEL_BYTES);
        assert!(valid_geometry(
            WIDTH,
            HEIGHT,
            padded_pitch,
            OFFSET,
            padded_end
        ));
    }

    #[test]
    fn rejects_invalid_geometry_without_arithmetic_overflow() {
        for (width, height, pitch, offset) in [
            (0, HEIGHT, PITCH, OFFSET),
            (WIDTH, 0, PITCH, OFFSET),
            (MAX_DIMENSION + 1, HEIGHT, PITCH, OFFSET),
            (WIDTH, MAX_DIMENSION + 1, PITCH, OFFSET),
            (WIDTH, HEIGHT, PITCH - PIXEL_BYTES, OFFSET),
            (WIDTH, HEIGHT, PITCH + 1, OFFSET),
            (WIDTH, HEIGHT, PITCH, OFFSET + 1),
            (u32::MAX, u32::MAX, u32::MAX, u32::MAX),
            (
                WIDTH,
                HEIGHT,
                u32::MAX & !(PIXEL_BYTES - 1),
                u32::MAX & !(PIXEL_BYTES - 1),
            ),
        ] {
            assert!(!valid_geometry(width, height, pitch, offset, END_OF_FRAME));
        }
    }

    fn convert_ffi(
        format: u32,
        width: u32,
        height: u32,
        pitch: u32,
        hot: (u32, u32),
        shape: &[u8],
    ) -> Option<Vec<u32>> {
        let count = width.min(CURSOR_MAX_DIMENSION) * height.min(CURSOR_MAX_DIMENSION);
        let mut pixels = vec![0x1234_5678; count as usize];
        let ok = unsafe {
            lightning_cursor_convert(
                format,
                width,
                height,
                pitch,
                hot.0,
                hot.1,
                shape.as_ptr(),
                shape.len(),
                pixels.as_mut_ptr(),
                pixels.len(),
            )
        };
        ok.then_some(pixels)
    }

    #[test]
    fn monochrome_truth_table_and_inverted_outline() {
        let mut shape = vec![0u8; (CURSOR_PITCH * 2 * CURSOR_MONOCHROME_PLANES) as usize];
        shape[0] = 0b0011_0000;
        shape[CURSOR_PITCH as usize] = 0b1111_0000;
        shape[(CURSOR_PITCH * 2) as usize] = 0b0101_0000;
        let pixels = convert_ffi(CURSOR_MONOCHROME, 4, 2, CURSOR_PITCH, (0, 0), &shape).unwrap();
        assert_eq!(&pixels[..4], &[OPAQUE, WHITE, OPAQUE, WHITE]);
        assert_eq!(
            &pixels[4..],
            &[TRANSPARENT, TRANSPARENT, TRANSPARENT, OPAQUE]
        );
    }

    #[test]
    fn color_is_copied_and_masked_color_uses_the_alpha_mask() {
        let words = [RED, HALF_GREEN, 0xff00_0000, 0xff00_00ff];
        let shape: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let pitch = 4 * PIXEL_BYTES;
        assert_eq!(
            convert_ffi(CURSOR_COLOR, 4, 1, pitch, (3, 0), &shape).unwrap(),
            words
        );
        let masked = convert_ffi(CURSOR_MASKED_COLOR, 4, 1, pitch, (0, 0), &shape).unwrap();
        assert_eq!(masked, [OPAQUE | RED, WHITE, OPAQUE, WHITE]);
    }

    #[test]
    fn rejects_bad_geometry_hotspot_and_buffers() {
        let max = CURSOR_MAX_DIMENSION;
        let color_pitch = max * PIXEL_BYTES;
        let window = vec![0u8; CURSOR_SHAPE_BYTES as usize];
        assert!(
            convert_ffi(
                CURSOR_COLOR,
                max,
                max,
                color_pitch,
                (max - 1, max - 1),
                &window
            )
            .is_some()
        );
        for (format, width, height, pitch, hot) in [
            (0, 1, 1, CURSOR_PITCH, (0, 0)),
            (CURSOR_MASKED_COLOR + 1, 1, 1, CURSOR_PITCH, (0, 0)),
            (CURSOR_COLOR, 0, 1, CURSOR_PITCH, (0, 0)),
            (CURSOR_COLOR, 1, 0, CURSOR_PITCH, (0, 0)),
            (CURSOR_COLOR, max + 1, 1, color_pitch + PIXEL_BYTES, (0, 0)),
            (CURSOR_COLOR, 1, max + 1, CURSOR_PITCH, (0, 0)),
            (CURSOR_COLOR, 2, 1, CURSOR_PITCH, (0, 0)),
            (CURSOR_COLOR, 1, 1, CURSOR_PITCH + 1, (0, 0)),
            (CURSOR_COLOR, 1, 1, CURSOR_PITCH, (1, 0)),
            (CURSOR_COLOR, 1, 1, CURSOR_PITCH, (0, 1)),
            (CURSOR_COLOR, max, max, CURSOR_SHAPE_BYTES, (0, 0)),
            (
                CURSOR_MONOCHROME,
                max,
                max,
                CURSOR_SHAPE_BYTES / max,
                (0, 0),
            ),
            (CURSOR_COLOR, u32::MAX, u32::MAX, u32::MAX, (0, 0)),
        ] {
            assert!(convert_ffi(format, width, height, pitch, hot, &window).is_none());
        }
        assert!(
            convert_ffi(CURSOR_COLOR, 2, 2, 2 * PIXEL_BYTES, (0, 0), &window[..15]).is_none()
        );
        let mut pixels = [0u32; 3];
        assert!(!unsafe {
            lightning_cursor_convert(
                CURSOR_COLOR,
                2,
                2,
                2 * PIXEL_BYTES,
                0,
                0,
                window.as_ptr(),
                window.len(),
                pixels.as_mut_ptr(),
                pixels.len(),
            )
        });
    }
}
