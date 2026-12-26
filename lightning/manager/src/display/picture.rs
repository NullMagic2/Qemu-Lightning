//! Module: lightning.manager.display.picture
//! Purpose: Scale guest pixels to the exact window pixels and cut them into strips.
//! Created: 2026-12-25
//! Architecture: Runs on the display thread and knows no widgets. The window then draws every
//! pixel once without scaling, and a small guest change replaces only the strips it touches.
use hextk::{
    color::RgbProfile,
    geometry::PixelDimensions,
    image::ImagePixels,
    surface::{CpuSurface, RgbaPixel},
};
use std::{
    ops::Range,
    sync::{Arc, Once},
};

pub const PIXEL_BYTES: usize = 4;
const STRIP_ROWS: u32 = 64;
/// Fixed-point fraction bits for scaling weights.
const WEIGHT_BITS: u32 = 8;
const WEIGHT_ONE: u32 = 1 << WEIGHT_BITS;

/// Keep strip buffers (`~480 KiB` at 1080p) inside glibc's warm heap arena instead of triggering
/// `mmap`/`munmap` + thousands of kernel page faults on every frame.
fn tune_strip_allocator() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        // SAFETY: standard glibc `mallopt` tuning constants (`M_MMAP_THRESHOLD`, `M_TRIM_THRESHOLD`).
        unsafe {
            libc::mallopt(libc::M_MMAP_THRESHOLD, 16 * 1024 * 1024);
            libc::mallopt(libc::M_TRIM_THRESHOLD, 32 * 1024 * 1024);
        }
    });
}

/// Byte order of the first three channels; the fourth byte is ignored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Blue,
    Red,
}

/// Borrowed guest pixels.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub order: Order,
    /// The first row in memory is the bottom one.
    pub flipped: bool,
    pub bytes: &'a [u8],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Area {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Area {
    pub fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }

    pub fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = (self.x + self.width).max(other.x + other.width);
        let bottom = (self.y + self.height).max(other.y + other.height);
        Self {
            x,
            y,
            width: right - x,
            height: bottom - y,
        }
    }

    pub fn clipped(self, width: u32, height: u32) -> Self {
        let x = self.x.min(width);
        let y = self.y.min(height);
        Self {
            x,
            y,
            width: self.width.min(width - x),
            height: self.height.min(height - y),
        }
    }
}

/// Where and how large the picture is drawn, in physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Target {
    pub width: u32,
    pub height: u32,
    /// Corner radius, or zero for square corners.
    pub radius: u32,
    /// Strip heights must be a multiple of this to land on whole logical pixels.
    pub step: u32,
    /// Requested in fullscreen, enabled by the worker only for text frames.
    pub fill_text: bool,
}

/// One horizontal band of the finished picture.
#[derive(Clone)]
pub struct Strip {
    pub area: Area,
    pub pixels: Arc<ImagePixels>,
}

impl Target {
    pub fn for_mode(self, text: bool) -> Self {
        Self { fill_text: self.fill_text && text, ..self }
    }

    /// Magnify glyphs without blending across character strokes.
    pub fn nearest(self, width: u32, height: u32) -> bool {
        self.fill_text && self.width >= width && self.height >= height
    }
}

/// Fill the screen for text, otherwise centre the unmodified guest aspect ratio.
pub fn place(width: u32, height: u32, target: Target) -> Area {
    if width == 0 || height == 0 || target.width == 0 || target.height == 0 {
        return Area::default();
    }
    if target.fill_text {
        return Area { x: 0, y: 0, width: target.width, height: target.height };
    }
    let step = target.step.max(1);
    let by_width = u64::from(target.width) * u64::from(height);
    let by_height = u64::from(target.height) * u64::from(width);
    let (fit_width, fit_height) = if by_width <= by_height {
        (target.width, (by_width / u64::from(width)) as u32)
    } else {
        ((by_height / u64::from(height)) as u32, target.height)
    };
    // Margins that cannot be divided exactly stay on a whole logical pixel.
    let snap = |margin: u32| margin / 2 / step * step;
    let fit_width = fit_width.max(1);
    let fit_height = fit_height.max(1);
    Area {
        x: snap(target.width - fit_width),
        y: snap(target.height - fit_height),
        width: fit_width,
        height: fit_height,
    }
}

/// The part of the placed picture that a changed guest area touches.
pub fn touched(damage: Area, (width, height): (u32, u32), placed: Area) -> Area {
    // Smooth scaling spreads a pixel over its neighbours.
    const SPREAD: u32 = 1;
    let along = |start: u32, length: u32, source: u32, output: u32| {
        let scale = |value: u32| u64::from(value) * u64::from(output);
        let source = u64::from(source.max(1));
        let first = (scale(start) / source) as u32;
        let last = scale(start + length).div_ceil(source) as u32;
        (first.saturating_sub(SPREAD), (last + SPREAD).min(output))
    };
    let damage = damage.clipped(width, height);

    if damage.is_empty() {
        return Area::default();
    }
    let (left, right) = along(damage.x, damage.width, width, placed.width);
    let (top, bottom) = along(damage.y, damage.height, height, placed.height);
    Area {
        x: placed.x + left,
        y: placed.y + top,
        width: right - left,
        height: bottom - top,
    }
}

pub fn strip_rows(target: Target) -> u32 {
    let step = target.step.max(1);
    STRIP_ROWS.div_ceil(step) * step
}

/// Per-strip source fingerprints and cached horizontal scaling table for CPU fallback paths.
#[derive(Default)]
pub struct StripCache {
    key: Option<(u32, u32, Order, bool, Area, Target)>,
    fingerprints: Vec<Option<[u64; 2]>>,
    columns: Option<Columns>,
    vrow: Vec<u8>,
}

impl StripCache {
    pub fn clear(&mut self) {
        self.key = None;
        self.fingerprints.clear();
        self.columns = None;
    }

    fn prepare(&mut self, source: &Source, placed: Area, target: Target, count: usize) {
        let key = (
            source.width,
            source.height,
            source.order,
            source.flipped,
            placed,
            target,
        );
        if self.key != Some(key) || self.fingerprints.len() != count {
            self.key = Some(key);
            self.fingerprints.clear();
            self.fingerprints.resize(count, None);
            self.columns = None;
        }
    }
}

/// Build the strips that show the damaged guest area.
pub fn strips(source: &Source, damage: Area, target: Target) -> Vec<Strip> {
    strips_with_cache(source, damage, target, None)
}

/// Build only the damaged strips whose source rows changed since the previous frame.
pub fn strips_cached(
    source: &Source,
    damage: Area,
    target: Target,
    cache: &mut StripCache,
) -> Vec<Strip> {
    strips_with_cache(source, damage, target, Some(cache))
}

fn strips_with_cache(
    source: &Source,
    damage: Area,
    target: Target,
    cache: Option<&mut StripCache>,
) -> Vec<Strip> {
    let placed = place(source.width, source.height, target);
    let damage = damage.clipped(source.width, source.height);

    if placed.is_empty() || damage.is_empty() {
        return Vec::new();
    }
    let rows = strip_rows(target);
    // Bilinear scaling reads one neighbour, so damage grows by a pixel on each side.
    let scale = |value: u32| {
        (u64::from(value) * u64::from(placed.height) / u64::from(source.height)) as u32
    };
    let first = scale(damage.y.saturating_sub(1)).saturating_sub(1) / rows;
    let last = (scale(damage.y + damage.height + 1) + 1).min(placed.height);
    cut(source, placed, target, first..last.div_ceil(rows), cache)
}

/// Fill the whole target, whatever the source's shape is.
pub fn stretch(source: &Source, target: Target) -> Vec<Strip> {
    let area = Area {
        x: 0,
        y: 0,
        width: target.width,
        height: target.height,
    };
    cut(
        source,
        area,
        target,
        0..area.height.div_ceil(strip_rows(target)),
        None,
    )
}

/// Scale the numbered strips of the placed picture, skipping strips whose source rows are identical.
fn cut(
    source: &Source,
    placed: Area,
    target: Target,
    numbers: Range<u32>,
    mut cache: Option<&mut StripCache>,
) -> Vec<Strip> {
    tune_strip_allocator();
    let rows = strip_rows(target);
    let total = placed.height.div_ceil(rows) as usize;
    if let Some(cache) = cache.as_deref_mut() {
        cache.prepare(source, placed, target, total);
    }
    let nearest = target.nearest(source.width, source.height);
    let unscaled = source.width == placed.width && source.height == placed.height;
    let mut local_columns = None;
    let mut local_vrow = Vec::new();
    let mut out = Vec::with_capacity(numbers.len());

    for index in numbers {
        let band = Area {
            x: placed.x,
            y: placed.y + index * rows,
            width: placed.width,
            height: rows.min(placed.height - index * rows),
        };
        if let Some(cache) = cache.as_deref_mut() {
            let fp = fingerprint(source, placed, band);
            if let Some(slot) = cache.fingerprints.get_mut(index as usize) {
                if *slot == fp && fp.is_some() {
                    continue;
                }
                *slot = fp;
            }
        }
        let strip = if unscaled {
            render_unscaled(source, placed, target, band)
        } else if let Some(cache) = cache.as_deref_mut() {
            let columns = cache
                .columns
                .get_or_insert_with(|| Columns::new(source.width, placed.width, nearest));
            render_scaled(source, placed, target, band, columns, &mut cache.vrow)
        } else {
            let columns =
                local_columns.get_or_insert_with(|| Columns::new(source.width, placed.width, nearest));
            render_scaled(source, placed, target, band, columns, &mut local_vrow)
        };
        if let Some(strip) = strip {
            out.push(strip);
        }
    }
    out
}

/// Fast 4-lane 128-bit fingerprint of the source rows that contribute to `band`.
fn fingerprint(source: &Source, placed: Area, band: Area) -> Option<[u64; 2]> {
    let (first_src, _, _) = sample(band.y - placed.y, source.height, placed.height);
    let (_, last_src, _) = sample(
        band.y - placed.y + band.height - 1,
        source.height,
        placed.height,
    );
    let row_bytes = source.width as usize * PIXEL_BYTES;
    let mut s0: u64 = 0xcbf2_9ce4_8422_2325;
    let mut s1: u64 = 0x8422_2325_cbf2_9ce4;
    let mut s2: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut s3: u64 = 0x517c_c1b7_2722_0a95;

    for src_y in first_src..=last_src {
        let line = source_row(source, src_y, row_bytes)?;
        let (blocks, tail) = line.as_chunks::<32>();
        for b in blocks {
            let w0 = u64::from_ne_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
            let w1 = u64::from_ne_bytes([b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]]);
            let w2 = u64::from_ne_bytes([b[16], b[17], b[18], b[19], b[20], b[21], b[22], b[23]]);
            let w3 = u64::from_ne_bytes([b[24], b[25], b[26], b[27], b[28], b[29], b[30], b[31]]);
            s0 = s0.rotate_left(13).wrapping_add(w0);
            s1 = s1.rotate_left(17).wrapping_add(w1);
            s2 = s2.rotate_left(23).wrapping_add(w2);
            s3 = s3.rotate_left(29).wrapping_add(w3);
        }
        let (words, rem) = tail.as_chunks::<8>();
        for w in words {
            s0 = s0.rotate_left(13).wrapping_add(u64::from_ne_bytes(*w));
        }
        for &byte in rem {
            s1 = s1.rotate_left(7).wrapping_add(u64::from(byte));
        }
        s0 ^= 0x9e37_79b9_7f4a_7c15;
        s2 = s2.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let h1 = (s0 ^ s2.rotate_left(31)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let h2 = (s1 ^ s3.rotate_left(27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    Some([h1 ^ (h1 >> 30), h2 ^ (h2 >> 31)])
}

#[inline]
fn source_row<'a>(source: &'a Source<'a>, y: u32, row_bytes: usize) -> Option<&'a [u8]> {
    let y = if source.flipped {
        source.height - 1 - y
    } else {
        y
    };
    let start = y as usize * source.stride;
    source.bytes.get(start..start + row_bytes)
}

/// Source pixel column indices and horizontal weights for each output column.
struct Columns {
    source_width: u32,
    left: Vec<u32>,
    right: Vec<u32>,
    weight: Vec<u16>,
    /// Four copies of each column's horizontal weight (`[w, w, w, w]`) for SIMD horizontal blend.
    #[cfg(target_arch = "x86_64")]
    weight_x4: Vec<u16>,
}

impl Columns {
    fn new(source: u32, output: u32, nearest: bool) -> Self {
        let cap = output as usize;
        let mut left = Vec::with_capacity(cap);
        let mut right = Vec::with_capacity(cap);
        let mut weight = Vec::with_capacity(cap);
        #[cfg(target_arch = "x86_64")]
        let mut weight_x4 = Vec::with_capacity(cap * 4);

        for x in 0..output {
            let (first, second, w) = filtered_sample(x, source, output, nearest);
            left.push(first);
            right.push(second);
            let w = w as u16;
            weight.push(w);
            #[cfg(target_arch = "x86_64")]
            weight_x4.extend_from_slice(&[w; 4]);
        }
        Self {
            source_width: source,
            left,
            right,
            weight,
            #[cfg(target_arch = "x86_64")]
            weight_x4,
        }
    }
}

fn filtered_sample(position: u32, source: u32, output: u32, nearest: bool) -> (u32, u32, u32) {
    if nearest {
        let centre = (u64::from(position) * 2 + 1) * u64::from(source);
        let index = (centre / (2 * u64::from(output))) as u32;
        return (index, index, 0);
    }
    sample(position, source, output)
}

/// The two source positions around an output pixel's centre and the second one's weight.
fn sample(position: u32, source: u32, output: u32) -> (u32, u32, u32) {
    if source == output {
        return (position, position, 0);
    }
    let one = i64::from(WEIGHT_ONE);
    let centre =
        (2 * i64::from(position) + 1) * i64::from(source) * one / (2 * i64::from(output)) - one / 2;
    let centre = centre.max(0);
    let first = ((centre / one) as u32).min(source - 1);
    let second = (first + 1).min(source - 1);
    (first, second, (centre % one) as u32)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn swizzle_row_avx2(src: &[u8], dst: &mut [RgbaPixel], blue_first: bool) {
    use std::arch::x86_64::*;
    let len = dst.len();
    let mask = if blue_first {
        _mm256_setr_epi8(
            2, 1, 0, -1, 6, 5, 4, -1, 10, 9, 8, -1, 14, 13, 12, -1,
            2, 1, 0, -1, 6, 5, 4, -1, 10, 9, 8, -1, 14, 13, 12, -1,
        )
    } else {
        _mm256_setr_epi8(
            0, 1, 2, -1, 4, 5, 6, -1, 8, 9, 10, -1, 12, 13, 14, -1,
            0, 1, 2, -1, 4, 5, 6, -1, 8, 9, 10, -1, 12, 13, 14, -1,
        )
    };
    let alpha = _mm256_set1_epi32(0xff00_0000u32 as i32);
    let src_ptr = src.as_ptr();
    let dst_ptr = dst.as_mut_ptr().cast::<u8>();
    let mut i = 0usize;
    while i + 8 <= len {
        let off = i * PIXEL_BYTES;
        let v = _mm256_loadu_si256(src_ptr.add(off).cast());
        let out = _mm256_or_si256(_mm256_shuffle_epi8(v, mask), alpha);
        _mm256_storeu_si256(dst_ptr.add(off).cast(), out);
        i += 8;
    }
    swizzle_row_scalar(&src[i * PIXEL_BYTES..], &mut dst[i..], blue_first);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
unsafe fn swizzle_row_ssse3(src: &[u8], dst: &mut [RgbaPixel], blue_first: bool) {
    use std::arch::x86_64::*;
    let len = dst.len();
    let mask = if blue_first {
        _mm_setr_epi8(2, 1, 0, -1, 6, 5, 4, -1, 10, 9, 8, -1, 14, 13, 12, -1)
    } else {
        _mm_setr_epi8(0, 1, 2, -1, 4, 5, 6, -1, 8, 9, 10, -1, 12, 13, 14, -1)
    };
    let alpha = _mm_set1_epi32(0xff00_0000u32 as i32);
    let src_ptr = src.as_ptr();
    let dst_ptr = dst.as_mut_ptr().cast::<u8>();
    let mut i = 0usize;
    while i + 4 <= len {
        let off = i * PIXEL_BYTES;
        let v = _mm_loadu_si128(src_ptr.add(off).cast());
        let out = _mm_or_si128(_mm_shuffle_epi8(v, mask), alpha);
        _mm_storeu_si128(dst_ptr.add(off).cast(), out);
        i += 4;
    }
    swizzle_row_scalar(&src[i * PIXEL_BYTES..], &mut dst[i..], blue_first);
}

#[inline]
fn swizzle_row_scalar(src: &[u8], dst: &mut [RgbaPixel], blue_first: bool) {
    if blue_first {
        for (out, px) in dst.iter_mut().zip(src.chunks_exact(PIXEL_BYTES)) {
            *out = RgbaPixel::new(px[2], px[1], px[0], u8::MAX);
        }
    } else {
        for (out, px) in dst.iter_mut().zip(src.chunks_exact(PIXEL_BYTES)) {
            *out = RgbaPixel::new(px[0], px[1], px[2], u8::MAX);
        }
    }
}

#[inline(never)]
fn render_unscaled(source: &Source, placed: Area, target: Target, band: Area) -> Option<Strip> {
    let width = band.width;
    let height = band.height;
    let size = PixelDimensions::new(width, height).ok()?;
    let row_bytes = width as usize * PIXEL_BYTES;
    let base_y = band.y - placed.y;
    if source.width < width || base_y + height > source.height {
        return None;
    }
    let count = width as usize * height as usize;
    let mut pixels: Vec<RgbaPixel> = Vec::with_capacity(count);
    let blue_first = source.order == Order::Blue;

    // SAFETY: `RgbaPixel` is `#[repr(C)]` plain bytes (`u8; 4`), and every row below overwrites
    // all `width * height` elements before `pixels` is read (on early `None`, `pixels` drops empty).
    #[cfg(target_arch = "x86_64")]
    let mode = if is_x86_feature_detected!("avx2") {
        2u8
    } else if is_x86_feature_detected!("ssse3") {
        1u8
    } else {
        0u8
    };
    let spare = &mut pixels.spare_capacity_mut()[..count];
    // SAFETY: `RgbaPixel` has no invalid bit patterns; we initialize every slot in the loop below.
    let dst_all =
        unsafe { std::slice::from_raw_parts_mut(spare.as_mut_ptr().cast::<RgbaPixel>(), count) };

    for (y, dst_row) in dst_all.chunks_exact_mut(width as usize).enumerate() {
        let line = source_row(source, base_y + y as u32, row_bytes)?;
        #[cfg(target_arch = "x86_64")]
        match mode {
            // SAFETY: CPU features checked above and `line.len() == dst_row.len() * 4`.
            2 => unsafe { swizzle_row_avx2(line, dst_row, blue_first) },
            1 => unsafe { swizzle_row_ssse3(line, dst_row, blue_first) },
            _ => swizzle_row_scalar(line, dst_row, blue_first),
        }
        #[cfg(not(target_arch = "x86_64"))]
        swizzle_row_scalar(line, dst_row, blue_first);
    }
    // SAFETY: all `count` pixels were initialized by the loop above.
    unsafe { pixels.set_len(count) };

    round(&mut pixels, band, placed, target.radius);
    let surface = surface_from_pixels(size, &pixels)?;
    Some(Strip {
        area: band,
        pixels: Arc::new(ImagePixels::new(surface, RgbProfile::Srgb)),
    })
}

#[inline(always)]
fn unpack_rgb(px: [u8; 4], blue_first: bool) -> u64 {
    if blue_first {
        u64::from(px[2]) | (u64::from(px[1]) << 16) | (u64::from(px[0]) << 32)
    } else {
        u64::from(px[0]) | (u64::from(px[1]) << 16) | (u64::from(px[2]) << 32)
    }
}

#[inline(always)]
fn pack_rgba(rgb: u64) -> RgbaPixel {
    RgbaPixel::new(rgb as u8, (rgb >> 16) as u8, (rgb >> 32) as u8, u8::MAX)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn blend_rows_vertical_avx2(upper: &[u8], lower: &[u8], dst: &mut [u8], weight: u16) {
    use std::arch::x86_64::*;
    let len = upper.len();
    let w1 = _mm256_set1_epi16(weight as i16);
    let w0 = _mm256_set1_epi16((WEIGHT_ONE as u16 - weight) as i16);
    let zero = _mm256_setzero_si256();
    let u_ptr = upper.as_ptr();
    let l_ptr = lower.as_ptr();
    let d_ptr = dst.as_mut_ptr();
    let mut i = 0usize;
    while i + 32 <= len {
        let u = _mm256_loadu_si256(u_ptr.add(i).cast());
        let l = _mm256_loadu_si256(l_ptr.add(i).cast());
        let u_lo = _mm256_unpacklo_epi8(u, zero);
        let l_lo = _mm256_unpacklo_epi8(l, zero);
        let u_hi = _mm256_unpackhi_epi8(u, zero);
        let l_hi = _mm256_unpackhi_epi8(l, zero);
        let s_lo = _mm256_srli_epi16(
            _mm256_add_epi16(_mm256_mullo_epi16(u_lo, w0), _mm256_mullo_epi16(l_lo, w1)),
            8,
        );
        let s_hi = _mm256_srli_epi16(
            _mm256_add_epi16(_mm256_mullo_epi16(u_hi, w0), _mm256_mullo_epi16(l_hi, w1)),
            8,
        );
        let packed = _mm256_packus_epi16(s_lo, s_hi);
        _mm256_storeu_si256(d_ptr.add(i).cast(), packed);
        i += 32;
    }
    blend_rows_vertical_scalar(&upper[i..], &lower[i..], &mut dst[i..], weight);
}

#[inline]
fn blend_rows_vertical_scalar(upper: &[u8], lower: &[u8], dst: &mut [u8], weight: u16) {
    let w1 = u32::from(weight);
    let w0 = WEIGHT_ONE - w1;
    for ((&u, &l), d) in upper.iter().zip(lower).zip(dst) {
        *d = ((u32::from(u) * w0 + u32::from(l) * w1) >> WEIGHT_BITS) as u8;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn scale_row_horizontal_avx2(
    vrow: &[[u8; 4]],
    columns: &Columns,
    dst: &mut [RgbaPixel],
    blue_first: bool,
) {
    use std::arch::x86_64::*;
    let len = dst.len();
    let v256 = _mm256_set1_epi16(WEIGHT_ONE as i16);
    let shuf256 = if blue_first {
        _mm256_setr_epi8(
            2, 1, 0, -1, 6, 5, 4, -1, 10, 9, 8, -1, 14, 13, 12, -1,
            2, 1, 0, -1, 6, 5, 4, -1, 10, 9, 8, -1, 14, 13, 12, -1,
        )
    } else {
        _mm256_setr_epi8(
            0, 1, 2, -1, 4, 5, 6, -1, 8, 9, 10, -1, 12, 13, 14, -1,
            0, 1, 2, -1, 4, 5, 6, -1, 8, 9, 10, -1, 12, 13, 14, -1,
        )
    };
    let alpha256 = _mm256_set1_epi32(0xff00_0000u32 as i32);
    let src_ptr = vrow.as_ptr();
    let left_ptr = columns.left.as_ptr();
    let w1_ptr = columns.weight_x4.as_ptr();
    let dst_ptr = dst.as_mut_ptr().cast::<u8>();

    #[inline(always)]
    unsafe fn blend4(
        src_ptr: *const [u8; 4],
        left_ptr: *const u32,
        w1_ptr: *const u16,
        v256: __m256i,
        x: usize,
    ) -> __m256i {
        let p0 = std::ptr::read_unaligned(src_ptr.add(*left_ptr.add(x) as usize).cast::<u64>());
        let p1 = std::ptr::read_unaligned(src_ptr.add(*left_ptr.add(x + 1) as usize).cast::<u64>());
        let p2 = std::ptr::read_unaligned(src_ptr.add(*left_ptr.add(x + 2) as usize).cast::<u64>());
        let p3 = std::ptr::read_unaligned(src_ptr.add(*left_ptr.add(x + 3) as usize).cast::<u64>());
        let lo = _mm_set_epi64x(p1 as i64, p0 as i64);
        let hi = _mm_set_epi64x(p3 as i64, p2 as i64);
        let left_u8 = _mm_castps_si128(_mm_shuffle_ps(
            _mm_castsi128_ps(lo),
            _mm_castsi128_ps(hi),
            0x88,
        ));
        let right_u8 = _mm_castps_si128(_mm_shuffle_ps(
            _mm_castsi128_ps(lo),
            _mm_castsi128_ps(hi),
            0xDD,
        ));
        let left_16 = _mm256_cvtepu8_epi16(left_u8);
        let right_16 = _mm256_cvtepu8_epi16(right_u8);
        let w1 = _mm256_loadu_si256(w1_ptr.add(x * 4).cast());
        let w0 = _mm256_sub_epi16(v256, w1);
        _mm256_srli_epi16(
            _mm256_add_epi16(
                _mm256_mullo_epi16(left_16, w0),
                _mm256_mullo_epi16(right_16, w1),
            ),
            8,
        )
    }

    let mut x = 0usize;
    while x + 8 <= len {
        let s0 = blend4(src_ptr, left_ptr, w1_ptr, v256, x);
        let s1 = blend4(src_ptr, left_ptr, w1_ptr, v256, x + 4);
        // `packus_epi16` interleaves 64-bit lanes [s0.lo, s1.lo | s0.hi, s1.hi]; `0xD8` restores
        // [s0.lo, s0.hi, s1.lo, s1.hi] (pixels 0..8 in exact order).
        let packed = _mm256_permute4x64_epi64(_mm256_packus_epi16(s0, s1), 0xD8);
        let out = _mm256_or_si256(_mm256_shuffle_epi8(packed, shuf256), alpha256);
        _mm256_storeu_si256(dst_ptr.add(x * PIXEL_BYTES).cast(), out);
        x += 8;
    }
    if x + 4 <= len {
        let s0 = blend4(src_ptr, left_ptr, w1_ptr, v256, x);
        let packed = _mm_packus_epi16(_mm256_castsi256_si128(s0), _mm256_extracti128_si256(s0, 1));
        let out = _mm_or_si128(
            _mm_shuffle_epi8(packed, _mm256_castsi256_si128(shuf256)),
            _mm256_castsi256_si128(alpha256),
        );
        _mm_storeu_si128(dst_ptr.add(x * PIXEL_BYTES).cast(), out);
        x += 4;
    }
    scale_row_horizontal_scalar(vrow, columns, x, dst, blue_first);
}

#[inline]
fn scale_row_horizontal_scalar(
    vrow: &[[u8; 4]],
    columns: &Columns,
    start: usize,
    dst: &mut [RgbaPixel],
    blue_first: bool,
) {
    const LANE_MASK: u64 = 0x0000_00ff_00ff_00ff;
    for x in start..dst.len() {
        let left = columns.left[x] as usize;
        let right = columns.right[x] as usize;
        let w1 = u64::from(columns.weight[x]);
        let u_l = vrow[left];
        dst[x] = if w1 == 0 {
            if blue_first {
                RgbaPixel::new(u_l[2], u_l[1], u_l[0], u8::MAX)
            } else {
                RgbaPixel::new(u_l[0], u_l[1], u_l[2], u8::MAX)
            }
        } else {
            let u_r = vrow[right];
            let w0 = u64::from(WEIGHT_ONE) - w1;
            let mixed = ((unpack_rgb(u_l, blue_first) * w0 + unpack_rgb(u_r, blue_first) * w1)
                >> WEIGHT_BITS)
                & LANE_MASK;
            pack_rgba(mixed)
        };
    }
}

#[inline(never)]
fn render_scaled(
    source: &Source,
    placed: Area,
    target: Target,
    band: Area,
    columns: &Columns,
    vrow_bytes: &mut Vec<u8>,
) -> Option<Strip> {
    let width = band.width;
    let height = band.height;
    let size = PixelDimensions::new(width, height).ok()?;
    let row_bytes = source.width as usize * PIXEL_BYTES;
    let blue_first = source.order == Order::Blue;
    let src_width = source.width as usize;
    if src_width == 0
        || columns.source_width != source.width
        || columns.left.len() != width as usize
    {
        return None;
    }
    let count = width as usize * height as usize;
    let mut pixels: Vec<RgbaPixel> = Vec::with_capacity(count);
    let spare = &mut pixels.spare_capacity_mut()[..count];
    // SAFETY: `RgbaPixel` is POD and every slot is written before `set_len(count)`.
    let dst_all =
        unsafe { std::slice::from_raw_parts_mut(spare.as_mut_ptr().cast::<RgbaPixel>(), count) };

    // Reuse one L1-hot vertically-blended source row (+1 duplicated tail pixel so `[left, left+1]`
    // is always valid) across all strips without reallocating or zero-filling per strip.
    let needed = (src_width + 1) * PIXEL_BYTES;
    if vrow_bytes.len() < needed {
        vrow_bytes.resize(needed, 0);
    }
    let vrow_buf = &mut vrow_bytes[..needed];
    #[cfg(target_arch = "x86_64")]
    let use_avx2 = is_x86_feature_detected!("avx2");

    for (y, dst_row) in dst_all.chunks_exact_mut(width as usize).enumerate() {
        let (first, second, weight) =
            filtered_sample(band.y - placed.y + y as u32, source.height, placed.height,
                target.nearest(source.width, source.height));
        let upper = source_row(source, first, row_bytes)?;

        if weight == 0 {
            vrow_buf[..row_bytes].copy_from_slice(upper);
        } else {
            let lower = source_row(source, second, row_bytes)?;
            #[cfg(target_arch = "x86_64")]
            if use_avx2 {
                // SAFETY: AVX2 checked above; slices have identical `row_bytes` length.
                unsafe {
                    blend_rows_vertical_avx2(upper, lower, &mut vrow_buf[..row_bytes], weight as u16)
                };
            } else {
                blend_rows_vertical_scalar(
                    upper,
                    lower,
                    &mut vrow_buf[..row_bytes],
                    weight as u16,
                );
            }
            #[cfg(not(target_arch = "x86_64"))]
            blend_rows_vertical_scalar(upper, lower, &mut vrow_buf[..row_bytes], weight as u16);
        }
        // Duplicate the last pixel so `[left, left + 1]` is valid even when `left == src_width - 1`.
        let last = row_bytes - PIXEL_BYTES;
        vrow_buf.copy_within(last..row_bytes, row_bytes);
        let vrow_px = vrow_buf.as_chunks::<PIXEL_BYTES>().0;

        #[cfg(target_arch = "x86_64")]
        if use_avx2 {
            // SAFETY: AVX2 checked above; `columns.left[x] < src_width` and `vrow_px.len() == src_width + 1`.
            unsafe { scale_row_horizontal_avx2(vrow_px, columns, dst_row, blue_first) };
        } else {
            scale_row_horizontal_scalar(vrow_px, columns, 0, dst_row, blue_first);
        }
        #[cfg(not(target_arch = "x86_64"))]
        scale_row_horizontal_scalar(vrow_px, columns, 0, dst_row, blue_first);
    }
    // SAFETY: all `count` pixels were initialized by the loop above.
    unsafe { pixels.set_len(count) };

    round(&mut pixels, band, placed, target.radius);
    let surface = surface_from_pixels(size, &pixels)?;
    Some(Strip {
        area: band,
        pixels: Arc::new(ImagePixels::new(surface, RgbProfile::Srgb)),
    })
}

/// Populate a HexTk `CpuSurface` from a row-major `RgbaPixel` buffer.
fn surface_from_pixels(size: PixelDimensions, pixels: &[RgbaPixel]) -> Option<CpuSurface> {
    let mut surface = CpuSurface::new(size, RgbaPixel::TRANSPARENT).ok()?;
    let width = size.width() as usize;
    for (y, row) in pixels.chunks_exact(width).enumerate() {
        for (x, &px) in row.iter().enumerate() {
            surface.set_pixel(x as u32, y as u32, px).ok()?;
        }
    }
    Some(surface)
}

/// Round the picture itself, including frames inset on either axis.
fn round(pixels: &mut [RgbaPixel], band: Area, placed: Area, radius: u32) {
    if radius == 0 {
        return;
    }
    let band = Area { x: band.x - placed.x, y: band.y - placed.y, ..band };
    let target = Target { width: placed.width, height: placed.height, radius, ..Target::default() };
    // Skip strips that do not intersect either the top or bottom corner rows.
    let bottom_start = target.height.saturating_sub(target.radius);
    if band.y >= target.radius && band.y + band.height <= bottom_start {
        return;
    }
    let radius = f64::from(target.radius);
    let left_end = target.radius.saturating_sub(band.x).min(band.width);
    let right_start = target
        .width
        .saturating_sub(target.radius)
        .saturating_sub(band.x)
        .min(band.width)
        .max(left_end);
    let width = band.width as usize;

    for y in 0..band.height {
        let from_edge = (band.y + y).min(target.height.saturating_sub(1 + band.y + y));
        if from_edge >= target.radius {
            continue;
        }
        let vertical = radius - f64::from(from_edge) - 0.5;
        let row = &mut pixels[y as usize * width..(y as usize + 1) * width];
        let mut fade_x = |x: u32| {
            let from_side = (band.x + x).min(target.width.saturating_sub(1 + band.x + x));
            let horizontal = radius - f64::from(from_side) - 0.5;
            let cover = (radius + 0.5 - horizontal.hypot(vertical)).clamp(0.0, 1.0);
            if cover < 1.0 {
                row[x as usize].alpha = (cover * f64::from(u8::MAX)).round() as u8;
            }
        };
        for x in 0..left_end {
            fade_x(x);
        }
        for x in right_start..band.width {
            fade_x(x);
        }
    }
}
