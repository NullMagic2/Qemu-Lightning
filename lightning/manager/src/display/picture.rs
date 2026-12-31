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
use std::{ops::Range, sync::Arc};

pub const PIXEL_BYTES: usize = 4;
const STRIP_ROWS: u32 = 64;
/// Fixed-point fraction bits for scaling weights.
const WEIGHT_BITS: u32 = 8;
const WEIGHT_ONE: u32 = 1 << WEIGHT_BITS;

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

/// Scale the numbered strips of the placed picture, skipping strips whose source rows are identical.
fn cut(
    source: &Source,
    placed: Area,
    target: Target,
    numbers: Range<u32>,
    mut cache: Option<&mut StripCache>,
) -> Vec<Strip> {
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
}

impl Columns {
    fn new(source: u32, output: u32, nearest: bool) -> Self {
        let cap = output as usize;
        let mut left = Vec::with_capacity(cap);
        let mut right = Vec::with_capacity(cap);
        let mut weight = Vec::with_capacity(cap);

        for x in 0..output {
            let (first, second, w) = filtered_sample(x, source, output, nearest);
            left.push(first);
            right.push(second);
            weight.push(w as u16);
        }
        Self {
            source_width: source,
            left,
            right,
            weight,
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

#[inline(always)]
fn pixel_from_raw(px: &[u8], blue_first: bool) -> RgbaPixel {
    if blue_first {
        RgbaPixel::new(px[2], px[1], px[0], u8::MAX)
    } else {
        RgbaPixel::new(px[0], px[1], px[2], u8::MAX)
    }
}

/// Build a single unscaled strip directly into `CpuSurface`.
fn render_unscaled(source: &Source, placed: Area, target: Target, band: Area) -> Option<Strip> {
    let width = band.width as usize;
    let size = PixelDimensions::new(band.width, band.height).ok()?;
    let row_bytes = width * PIXEL_BYTES;
    let base_y = band.y - placed.y;
    if source.width < band.width || base_y + band.height > source.height {
        return None;
    }
    let blue_first = source.order == Order::Blue;
    let mut surface = CpuSurface::new(size, RgbaPixel::TRANSPARENT).ok()?;

    for y in 0..band.height {
        let line = source_row(source, base_y + y, row_bytes)?;
        let chunks = line.as_chunks::<PIXEL_BYTES>().0;
        for (x, px) in chunks.iter().enumerate() {
            let rgba = if blue_first {
                RgbaPixel::new(px[2], px[1], px[0], u8::MAX)
            } else {
                RgbaPixel::new(px[0], px[1], px[2], u8::MAX)
            };
            surface.set_pixel(x as u32, y, rgba).ok()?;
        }
    }
    round_surface(&mut surface, band, placed, target.radius);
    Some(Strip {
        area: band,
        pixels: Arc::new(ImagePixels::new(surface, RgbProfile::Srgb)),
    })
}

#[inline(always)]
fn unpack_rgb<const N: usize>(px: [u8; N], blue_first: bool) -> u64 {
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

#[inline]
fn blend_rows_vertical(upper: &[u8], lower: &[u8], dst: &mut [u8], weight: u16) {
    let w1 = u32::from(weight);
    let w0 = WEIGHT_ONE - w1;
    for ((&u, &l), d) in upper.iter().zip(lower).zip(dst) {
        *d = ((u32::from(u) * w0 + u32::from(l) * w1) >> WEIGHT_BITS) as u8;
    }
}

/// For enlarged UI strokes, narrow the transition without losing the
/// antialiasing Windows already drew. At 1:1 every sample stays exact.
fn text_sample(pos: u32, src: u32, dst: u32) -> (u32, u32, u32) {
    let (a, b, w) = sample(pos, src, dst);
    let t = w as f32 / WEIGHT_ONE as f32;
    (a, b, (t * t * (3.0 - 2.0 * t) * WEIGHT_ONE as f32).round() as u32)
}

/// A reduced pixel covers an interval of source pixels. Differences of
/// rounded endpoints sum to exactly one, even at fractional DPI.
fn coverage(pos: u32, src: u32, dst: u32) -> impl Iterator<Item = (usize, u64)> {
    let start = pos * src;
    let end = start + src;
    let mut previous = 0;
    (start / dst..end.div_ceil(dst)).map(move |i| {
        let span = ((i + 1) * dst).min(end) - start;
        let next = (span * WEIGHT_ONE + src / 2) / src;
        let weight = next - previous;
        previous = next;
        (i as usize, u64::from(weight))
    })
}

/// One scratch row. Never allocate a second full-size intermediate or
/// resample the previous host frame while dragging a window edge.
pub(crate) fn scale_rgb24(rgb: &[u8], width: u32, target: PixelDimensions) -> Vec<RgbaPixel> {
    let stride = width as usize * 3;
    let height = (rgb.len() / stride) as u32;
    let (w, h) = (target.width(), target.height());
    let mut pixels = Vec::with_capacity(w as usize * h as usize);
    let mut scratch = vec![0; stride];
    let row = |y: usize| &rgb[y * stride..][..stride];
    let mut sums = if h < height { vec![0u16; stride] } else { Vec::new() };
    let mut taps = Vec::new();
    let columns: Vec<_> = (0..w).map(|x| {
        if w >= width { return text_sample(x, width, w); }
        let start = taps.len();
        taps.extend(coverage(x, width, w));
        (start as u32, taps.len() as u32, 0)
    }).collect();
    for y in 0..h {
        let line = if h < height {
            sums.fill(0);
            for (i, weight) in coverage(y, height, h) {
                for (sum, &c) in sums.iter_mut().zip(row(i)) {
                    *sum += u16::from(c) * weight as u16;
                }
            }
            for (dst, sum) in scratch.iter_mut().zip(&sums) {
                *dst = (sum >> WEIGHT_BITS) as u8;
            }
            &scratch[..]
        } else {
            let (top, bottom, weight) = text_sample(y, height, h);
            if weight == 0 { row(top as usize) } else {
                blend_rows_vertical(row(top as usize), row(bottom as usize), &mut scratch, weight as u16);
                &scratch[..]
            }
        };
        let src = line.as_chunks::<3>().0;
        pixels.extend(columns.iter().map(|&(left, right, weight)| {
            let value = if w < width {
                taps[left as usize..right as usize].iter()
                    .map(|&(i, coeff)| unpack_rgb(src[i], false) * coeff).sum()
            } else {
                let a = unpack_rgb(src[left as usize], false);
                let b = unpack_rgb(src[right as usize], false);
                a * u64::from(WEIGHT_ONE - weight) + b * u64::from(weight)
            };
            pack_rgba(value >> WEIGHT_BITS)
        }));
    }
    pixels
}

/// Build a single scaled strip directly into `CpuSurface`.
fn render_scaled(
    source: &Source,
    placed: Area,
    target: Target,
    band: Area,
    columns: &Columns,
    vrow_bytes: &mut Vec<u8>,
) -> Option<Strip> {
    const LANE_MASK: u64 = 0x0000_00ff_00ff_00ff;
    let width = band.width as usize;
    let size = PixelDimensions::new(band.width, band.height).ok()?;
    let row_bytes = source.width as usize * PIXEL_BYTES;
    let blue_first = source.order == Order::Blue;
    if source.width == 0
        || columns.source_width != source.width
        || columns.left.len() != width
    {
        return None;
    }
    let mut surface = CpuSurface::new(size, RgbaPixel::TRANSPARENT).ok()?;
    if vrow_bytes.len() < row_bytes {
        vrow_bytes.resize(row_bytes, 0);
    }
    let vrow_buf = &mut vrow_bytes[..row_bytes];
    let nearest = target.nearest(source.width, source.height);
    let left_cols = &columns.left;
    let right_cols = &columns.right;
    let weights = &columns.weight;

    for y in 0..band.height {
        let (first, second, weight) =
            filtered_sample(band.y - placed.y + y, source.height, placed.height, nearest);
        let upper = source_row(source, first, row_bytes)?;
        let row_src: &[u8] = if weight == 0 {
            upper
        } else {
            let lower = source_row(source, second, row_bytes)?;
            blend_rows_vertical(upper, lower, vrow_buf, weight as u16);
            vrow_buf
        };
        let vrow_px = row_src.as_chunks::<PIXEL_BYTES>().0;

        if nearest {
            for (x, &l) in left_cols.iter().enumerate() {
                let p = vrow_px[l as usize];
                let rgba = if blue_first {
                    RgbaPixel::new(p[2], p[1], p[0], u8::MAX)
                } else {
                    RgbaPixel::new(p[0], p[1], p[2], u8::MAX)
                };
                surface.set_pixel(x as u32, y, rgba).ok()?;
            }
        } else {
            for (x, ((&l, &r), &w)) in left_cols.iter().zip(right_cols).zip(weights).enumerate() {
                let u_l = vrow_px[l as usize];
                let w1 = u64::from(w);
                let rgba = if w1 == 0 {
                    pixel_from_raw(&u_l, blue_first)
                } else {
                    let u_r = vrow_px[r as usize];
                    let w0 = u64::from(WEIGHT_ONE) - w1;
                    let mixed = ((unpack_rgb(u_l, blue_first) * w0
                        + unpack_rgb(u_r, blue_first) * w1)
                        >> WEIGHT_BITS)
                        & LANE_MASK;
                    pack_rgba(mixed)
                };
                surface.set_pixel(x as u32, y, rgba).ok()?;
            }
        }
    }
    round_surface(&mut surface, band, placed, target.radius);
    Some(Strip {
        area: band,
        pixels: Arc::new(ImagePixels::new(surface, RgbProfile::Srgb)),
    })
}

/// Round the picture itself, touching only the corner pixels of the top/bottom strips.
fn round_surface(surface: &mut CpuSurface, band: Area, placed: Area, radius: u32) {
    if radius == 0 {
        return;
    }
    let rel_x = band.x - placed.x;
    let rel_y = band.y - placed.y;
    let bottom_start = placed.height.saturating_sub(radius);
    if rel_y >= radius && rel_y + band.height <= bottom_start {
        return;
    }
    let radius_f = f64::from(radius);
    let left_end = radius.saturating_sub(rel_x).min(band.width);
    let right_start = placed
        .width
        .saturating_sub(radius)
        .saturating_sub(rel_x)
        .min(band.width)
        .max(left_end);

    for y in 0..band.height {
        let from_edge = (rel_y + y).min(placed.height.saturating_sub(1 + rel_y + y));
        if from_edge >= radius {
            continue;
        }
        let vertical = radius_f - f64::from(from_edge) - 0.5;
        let mut fade_x = |x: u32| {
            let from_side = (rel_x + x).min(placed.width.saturating_sub(1 + rel_x + x));
            let horizontal = radius_f - f64::from(from_side) - 0.5;
            let cover = (radius_f + 0.5 - horizontal.hypot(vertical)).clamp(0.0, 1.0);
            if cover < 1.0 {
                if let Some(mut px) = surface.pixel(x, y) {
                    px.alpha = (cover * f64::from(u8::MAX)).round() as u8;
                    let _ = surface.set_pixel(x, y, px);
                }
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
