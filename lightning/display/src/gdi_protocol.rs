//! Module: lightning.display.gdi_protocol
//! Purpose: Bounded GDI command wire decoder, validation, transfer leases, and canvas ledger.
//! Created: 2026-12-25
//! Architecture: Allocation-free pure Rust replacing `common/byte_view.hpp` and `gdi_protocol.{hpp,cpp}`.

use crate::types::{
    LIGHTNING_GDI_BAD_PACKET, LIGHTNING_GDI_BAD_SEQUENCE, LIGHTNING_GDI_BATCH_INCOMPLETE,
    LIGHTNING_GDI_BEGIN_GROUP, LIGHTNING_GDI_BIND, LIGHTNING_GDI_BLEND_UPLOAD, LIGHTNING_GDI_BUSY,
    LIGHTNING_GDI_CLIP_BYTES, LIGHTNING_GDI_COMMAND_BYTES, LIGHTNING_GDI_COPY,
    LIGHTNING_GDI_END_GROUP, LIGHTNING_GDI_EXTERNAL_IMAGE, LIGHTNING_GDI_EXTERNAL_IMAGE_BYTES,
    LIGHTNING_GDI_EXTERNAL_IMAGE_VERSION, LIGHTNING_GDI_EXTERNAL_REPLACEABLE, LIGHTNING_GDI_FENCE,
    LIGHTNING_GDI_FILL, LIGHTNING_GDI_GPU_FAILURE, LIGHTNING_GDI_GRADIENT,
    LIGHTNING_GDI_GRADIENT_BYTES, LIGHTNING_GDI_GRADIENT_COORDINATE_LIMIT,
    LIGHTNING_GDI_GRADIENT_TRIANGLE, LIGHTNING_GDI_GRADIENT_VERSION, LIGHTNING_GDI_MAGIC,
    LIGHTNING_GDI_MASK_COVERAGE8, LIGHTNING_GDI_MASK_MONO1, LIGHTNING_GDI_MASK_NONE,
    LIGHTNING_GDI_MASK_SPACE_DESTINATION, LIGHTNING_GDI_MASK_SPACE_NONE,
    LIGHTNING_GDI_MASK_SPACE_SOURCE, LIGHTNING_GDI_MAX_DIMENSION, LIGHTNING_GDI_MAX_PENDING_FENCES,
    LIGHTNING_GDI_MAX_PIXEL_BYTES, LIGHTNING_GDI_MAX_RECTS, LIGHTNING_GDI_MAX_SURFACE_BYTES,
    LIGHTNING_GDI_MAX_SURFACES, LIGHTNING_GDI_NOT_READY, LIGHTNING_GDI_NO_MEMORY, LIGHTNING_GDI_OK,
    LIGHTNING_GDI_PATTERN_NONE, LIGHTNING_GDI_PATTERN_SOLID, LIGHTNING_GDI_PATTERN_TILE,
    LIGHTNING_GDI_PIXEL_BYTES, LIGHTNING_GDI_RASTER, LIGHTNING_GDI_RASTER_ALPHA_BLEND,
    LIGHTNING_GDI_RASTER_BYTES, LIGHTNING_GDI_RASTER_COLOR_KEY, LIGHTNING_GDI_RASTER_FLAGS,
    LIGHTNING_GDI_RASTER_GUARDED_SOURCE, LIGHTNING_GDI_RASTER_INVALID_LEFT,
    LIGHTNING_GDI_RASTER_INVALID_TOP, LIGHTNING_GDI_RASTER_LEGACY_VERSION,
    LIGHTNING_GDI_RASTER_MIRROR_X, LIGHTNING_GDI_RASTER_MIRROR_Y,
    LIGHTNING_GDI_RASTER_SOURCE_32BPP, LIGHTNING_GDI_RASTER_SOURCE_ALPHA,
    LIGHTNING_GDI_RASTER_VERSION, LIGHTNING_GDI_READBACK, LIGHTNING_GDI_ROP3,
    LIGHTNING_GDI_ROP_SOURCE_NONE, LIGHTNING_GDI_ROP_SOURCE_SCREEN,
    LIGHTNING_GDI_ROP_SOURCE_UPLOAD, LIGHTNING_GDI_SOURCE_32BPP, LIGHTNING_GDI_SOURCE_ALPHA,
    LIGHTNING_GDI_STALE_MODE, LIGHTNING_GDI_STRETCH_COLORONCOLOR, LIGHTNING_GDI_STRETCH_NONE,
    LIGHTNING_GDI_SURFACE_CREATE, LIGHTNING_GDI_SURFACE_DESTROY, LIGHTNING_GDI_SURFACE_SELECTORS,
    LIGHTNING_GDI_SURFACE_SOURCE_SHIFT, LIGHTNING_GDI_SURFACE_TARGET_MASK,
    LIGHTNING_GDI_UNSUPPORTED, LIGHTNING_GDI_UPLOAD, LIGHTNING_GDI_UPLOAD_BEGIN,
    LIGHTNING_GDI_UPLOAD_END, LIGHTNING_GDI_VERSION, LIGHTNING_MEMORY_ARENA_BYTES,
    LightningDisplayRect, LightningGdiCommand, LightningGdiExternalImage,
    LightningGdiGradientOperands, LightningGdiGradientVertex, LightningGdiRasterOperands,
    LightningGdiSignedRect,
};

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GdiStatus {
    Validated = LIGHTNING_GDI_OK,
    BadPacket = LIGHTNING_GDI_BAD_PACKET,
    StaleMode = LIGHTNING_GDI_STALE_MODE,
    BadSequence = LIGHTNING_GDI_BAD_SEQUENCE,
    Busy = LIGHTNING_GDI_BUSY,
    Unsupported = LIGHTNING_GDI_UNSUPPORTED,
    NotReady = LIGHTNING_GDI_NOT_READY,
    NoMemory = LIGHTNING_GDI_NO_MEMORY,
    GpuFailure = LIGHTNING_GDI_GPU_FAILURE,
    BatchIncomplete = LIGHTNING_GDI_BATCH_INCOMPLETE,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Mode {
    pub generation: u32,
    pub epoch: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SurfaceExtent {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SurfaceTable {
    pub extents: [SurfaceExtent; LIGHTNING_GDI_MAX_SURFACES],
}

impl Default for SurfaceTable {
    fn default() -> Self {
        Self {
            extents: [SurfaceExtent::default(); LIGHTNING_GDI_MAX_SURFACES],
        }
    }
}

pub const fn target_surface(selectors: u32) -> u32 {
    selectors & LIGHTNING_GDI_SURFACE_TARGET_MASK
}

pub const fn source_surface(selectors: u32) -> u32 {
    (selectors >> LIGHTNING_GDI_SURFACE_SOURCE_SHIFT) & LIGHTNING_GDI_SURFACE_TARGET_MASK
}

#[allow(dead_code)]
pub const fn surface_selectors(target: u32, source: u32) -> u32 {
    (target & LIGHTNING_GDI_SURFACE_TARGET_MASK)
        | ((source & LIGHTNING_GDI_SURFACE_TARGET_MASK) << LIGHTNING_GDI_SURFACE_SOURCE_SHIFT)
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RasterSourceView {
    pub physical_width: u32,
    pub physical_height: u32,
    pub logical_rect: LightningDisplayRect,
    pub valid_rect: LightningDisplayRect,
    pub screen_rect: LightningDisplayRect,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct StretchMapping {
    pub source: LightningDisplayRect,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Command {
    pub header: LightningGdiCommand,
    pub raster: LightningGdiRasterOperands,
    pub gradient: LightningGdiGradientOperands,
    pub external: LightningGdiExternalImage,
    pub clips: [LightningDisplayRect; LIGHTNING_GDI_MAX_RECTS],
}

impl Default for Command {
    fn default() -> Self {
        Self {
            header: LightningGdiCommand::default(),
            raster: LightningGdiRasterOperands::default(),
            gradient: LightningGdiGradientOperands::default(),
            external: LightningGdiExternalImage::default(),
            clips: [LightningDisplayRect::default(); LIGHTNING_GDI_MAX_RECTS],
        }
    }
}

pub fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice: [u8; 4] = bytes.get(offset..offset + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(slice))
}

fn read_u64_le(bytes: &[u8], offset: usize) -> Option<u64> {
    let slice: [u8; 8] = bytes.get(offset..offset + 8)?.try_into().ok()?;
    Some(u64::from_le_bytes(slice))
}

fn read_rect(bytes: &[u8], offset: usize) -> Option<LightningDisplayRect> {
    Some(LightningDisplayRect {
        x: read_u32_le(bytes, offset)?,
        y: read_u32_le(bytes, offset + 4)?,
        width: read_u32_le(bytes, offset + 8)?,
        height: read_u32_le(bytes, offset + 12)?,
    })
}

fn valid_rectangle(r: LightningDisplayRect, width: u32, height: u32) -> bool {
    width != 0
        && height != 0
        && width <= LIGHTNING_GDI_MAX_DIMENSION
        && height <= LIGHTNING_GDI_MAX_DIMENSION
        && r.width != 0
        && r.height != 0
        && r.x <= width
        && r.y <= height
        && r.width <= width - r.x
        && r.height <= height - r.y
}

fn inside(inner: LightningDisplayRect, outer: LightningDisplayRect) -> bool {
    inner.x >= outer.x
        && inner.y >= outer.y
        && inner.width != 0
        && inner.height != 0
        && inner.x - outer.x <= outer.width
        && inner.y - outer.y <= outer.height
        && inner.width <= outer.width - (inner.x - outer.x)
        && inner.height <= outer.height - (inner.y - outer.y)
}

fn overlaps(a: LightningDisplayRect, b: LightningDisplayRect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

fn empty_rect(r: LightningDisplayRect) -> bool {
    r == LightningDisplayRect::default()
}

fn valid_mode(mode: Mode) -> bool {
    mode.generation != 0
        && mode.epoch != 0
        && mode.width != 0
        && mode.height != 0
        && mode.width <= LIGHTNING_GDI_MAX_DIMENSION
        && mode.height <= LIGHTNING_GDI_MAX_DIMENSION
}

fn full_canvas(rect: LightningDisplayRect, mode: Mode) -> bool {
    rect == LightningDisplayRect {
        x: 0,
        y: 0,
        width: mode.width,
        height: mode.height,
    }
}

fn rop3_depends(table: u32, selector: u32) -> bool {
    if table > 255 {
        return false;
    }
    for combination in 0..8u32 {
        if (combination & selector) == 0
            && (((table >> combination) ^ (table >> (combination | selector))) & 1) != 0
        {
            return true;
        }
    }
    false
}

pub fn rop3_uses_source(table: u32) -> bool {
    rop3_depends(table, 2)
}

pub fn rop3_uses_pattern(table: u32) -> bool {
    rop3_depends(table, 4)
}

pub fn rop3_uses_destination(table: u32) -> bool {
    rop3_depends(table, 1)
}

fn span(
    offset: u32,
    bytes: u32,
    stride: u32,
    expected_stride: u32,
    rows: u32,
    end: &mut u32,
) -> bool {
    if offset != *end
        || !offset.is_multiple_of(4)
        || stride != expected_stride
        || bytes == 0
        || stride == 0
        || bytes as u64 != stride as u64 * rows as u64
        || bytes > LIGHTNING_GDI_MAX_PIXEL_BYTES - *end
    {
        return false;
    }
    *end += bytes;
    true
}

fn empty_span(offset: u32, bytes: u32, stride: u32) -> bool {
    offset == 0 && bytes == 0 && stride == 0
}

fn inside_signed(inner: LightningDisplayRect, outer: LightningGdiSignedRect) -> bool {
    outer.width != 0
        && outer.height != 0
        && outer.width <= i32::MAX as u32
        && outer.height <= i32::MAX as u32
        && (inner.x as i64) >= outer.x as i64
        && (inner.y as i64) >= outer.y as i64
        && (inner.x as i64) + (inner.width as i64) <= (outer.x as i64) + (outer.width as i64)
        && (inner.y as i64) + (inner.height as i64) <= (outer.y as i64) + (outer.height as i64)
}

pub fn validate_clip_batch(
    width: u32,
    height: u32,
    destination: LightningDisplayRect,
    clips: &[LightningDisplayRect],
) -> bool {
    if !valid_rectangle(destination, width, height) || clips.len() > LIGHTNING_GDI_MAX_RECTS {
        return false;
    }
    for (index, &clip) in clips.iter().enumerate() {
        if !valid_rectangle(clip, width, height) || !inside(clip, destination) {
            return false;
        }
        for &previous in &clips[..index] {
            if overlaps(clip, previous) {
                return false;
            }
        }
    }
    true
}

pub fn packed_transfer_size(width: u32, height: u32) -> Option<(u32, u32)> {
    if width == 0
        || height == 0
        || width > LIGHTNING_GDI_MAX_DIMENSION
        || height > LIGHTNING_GDI_MAX_DIMENSION
    {
        return None;
    }
    let row = width as u64 * LIGHTNING_GDI_PIXEL_BYTES as u64;
    let total = row * height as u64;
    if total > LIGHTNING_GDI_MAX_PIXEL_BYTES as u64 {
        return None;
    }
    Some((row as u32, total as u32))
}

#[allow(clippy::too_many_arguments)]
pub fn validate_rop3_inputs(
    width: u32,
    height: u32,
    destination: LightningDisplayRect,
    source_x: u32,
    source_y: u32,
    source_flags: u32,
    pattern_bgra: u32,
    table: u32,
    pixel_bytes: u32,
    source_width: u32,
    source_height: u32,
) -> bool {
    if !valid_rectangle(destination, width, height)
        || table > 255
        || (!rop3_uses_pattern(table) && pattern_bgra != 0)
    {
        return false;
    }
    let source = rop3_uses_source(table);
    let source_zero = source_x == 0 && source_y == 0;
    if source_flags == LIGHTNING_GDI_ROP_SOURCE_NONE {
        return !source && source_zero && pixel_bytes == 0;
    }
    if !source {
        return false;
    }
    if source_flags == LIGHTNING_GDI_ROP_SOURCE_SCREEN {
        return pixel_bytes == 0
            && valid_rectangle(
                LightningDisplayRect {
                    x: source_x,
                    y: source_y,
                    width: destination.width,
                    height: destination.height,
                },
                source_width,
                source_height,
            );
    }
    source_flags == LIGHTNING_GDI_ROP_SOURCE_UPLOAD
        && source_zero
        && packed_transfer_size(destination.width, destination.height)
            .is_some_and(|(_, total)| pixel_bytes == total)
}

pub fn metadata_size(opcode: u32, clip_count: u32) -> Option<u32> {
    if clip_count as usize > LIGHTNING_GDI_MAX_RECTS {
        return None;
    }
    let descriptor = match opcode {
        LIGHTNING_GDI_RASTER => LIGHTNING_GDI_RASTER_BYTES,
        LIGHTNING_GDI_GRADIENT => LIGHTNING_GDI_GRADIENT_BYTES,
        LIGHTNING_GDI_EXTERNAL_IMAGE => LIGHTNING_GDI_EXTERNAL_IMAGE_BYTES,
        _ => 0,
    };
    Some((LIGHTNING_GDI_COMMAND_BYTES + descriptor + clip_count as usize * LIGHTNING_GDI_CLIP_BYTES) as u32)
}

pub fn validate_external_image(
    width: u32,
    height: u32,
    destination: LightningDisplayRect,
    source_x: u32,
    source_y: u32,
    image: &LightningGdiExternalImage,
) -> bool {
    let row = image.width as u64 * LIGHTNING_GDI_PIXEL_BYTES as u64;
    let extent = image.stride as u64 * image.height as u64 + image.offset as u64;
    valid_rectangle(destination, width, height)
        && image.size as usize == LIGHTNING_GDI_EXTERNAL_IMAGE_BYTES
        && image.version == LIGHTNING_GDI_EXTERNAL_IMAGE_VERSION
        && image.context != 0
        && image.resource != 0
        && image.lease != 0
        && image.stride as u64 >= row
        && image.stride.is_multiple_of(LIGHTNING_GDI_PIXEL_BYTES)
        && image.offset.is_multiple_of(LIGHTNING_GDI_PIXEL_BYTES)
        && extent <= LIGHTNING_MEMORY_ARENA_BYTES as u64
        && valid_rectangle(
            LightningDisplayRect {
                x: source_x,
                y: source_y,
                width: destination.width,
                height: destination.height,
            },
            image.width,
            image.height,
        )
}

pub fn normalize_pattern_origin(origin: i32, extent: u32) -> Option<u32> {
    if extent == 0 || extent > LIGHTNING_GDI_MAX_DIMENSION {
        return None;
    }
    let ext = extent as i64;
    let remainder = (origin as i64) % ext;
    Some(if remainder < 0 {
        (remainder + ext) as u32
    } else {
        remainder as u32
    })
}

pub fn coloroncolor_clip_mapping(
    original_destination: LightningGdiSignedRect,
    source: LightningDisplayRect,
    clip: LightningDisplayRect,
) -> Option<StretchMapping> {
    if !valid_rectangle(source, LIGHTNING_GDI_MAX_DIMENSION, LIGHTNING_GDI_MAX_DIMENSION)
        || !valid_rectangle(clip, LIGHTNING_GDI_MAX_DIMENSION, LIGHTNING_GDI_MAX_DIMENSION)
        || !inside_signed(clip, original_destination)
    {
        return None;
    }
    let left = (clip.x as i64 - original_destination.x as i64) as u64;
    let top = (clip.y as i64 - original_destination.y as i64) as u64;
    let right = left + clip.width as u64;
    let bottom = top + clip.height as u64;
    let source_left = source.x as u64 + left * source.width as u64 / original_destination.width as u64;
    let source_top = source.y as u64 + top * source.height as u64 / original_destination.height as u64;
    let source_right =
        source.x as u64 + right * source.width as u64 / original_destination.width as u64;
    let source_bottom =
        source.y as u64 + bottom * source.height as u64 / original_destination.height as u64;
    if source_left >= source.x as u64 + source.width as u64
        || source_top >= source.y as u64 + source.height as u64
        || source_right > source.x as u64 + source.width as u64
        || source_bottom > source.y as u64 + source.height as u64
        || source_left > source_right
        || source_top > source_bottom
    {
        return None;
    }
    Some(StretchMapping {
        source: LightningDisplayRect {
            x: source_left as u32,
            y: source_top as u32,
            width: (source_right - source_left) as u32,
            height: (source_bottom - source_top) as u32,
        },
    })
}

pub fn validate_gradient_inputs(
    width: u32,
    height: u32,
    destination: LightningDisplayRect,
    operands: &LightningGdiGradientOperands,
) -> bool {
    let limit = LIGHTNING_GDI_GRADIENT_COORDINATE_LIMIT as i64;
    let bounded = |coord: i64| coord >= -limit && coord <= limit;
    let triangle = operands.mode == LIGHTNING_GDI_GRADIENT_TRIANGLE;
    let extents = operands.extents;
    let right = extents.x as i64 + extents.width as i64;
    let bottom = extents.y as i64 + extents.height as i64;

    if !valid_rectangle(destination, width, height)
        || operands.size as usize != LIGHTNING_GDI_GRADIENT_BYTES
        || operands.version != LIGHTNING_GDI_GRADIENT_VERSION
        || operands.reserved != 0
        || operands.mode > LIGHTNING_GDI_GRADIENT_TRIANGLE
        || !bounded(operands.origin_x as i64)
        || !bounded(operands.origin_y as i64)
        || !bounded(extents.x as i64)
        || !bounded(extents.y as i64)
        || !bounded(right)
        || !bounded(bottom)
        || extents.width == 0
        || extents.height == 0
        || extents.width as i64 > 2 * limit
        || extents.height as i64 > 2 * limit
        || !inside_signed(destination, extents)
    {
        return false;
    }

    let count = if triangle { 3 } else { 2 };
    for vertex in &operands.vertices[..count] {
        let x = vertex.x as i64 + operands.origin_x as i64;
        let y = vertex.y as i64 + operands.origin_y as i64;
        if !bounded(vertex.x as i64)
            || !bounded(vertex.y as i64)
            || !bounded(x)
            || !bounded(y)
            || vertex.blue > u16::MAX as u32
        {
            return false;
        }
    }
    if !triangle {
        let unused = operands.vertices[2];
        if operands.origin_x != 0
            || operands.origin_y != 0
            || unused != LightningGdiGradientVertex::default()
        {
            return false;
        }
        let first = operands.vertices[0];
        let second = operands.vertices[1];
        let left = first.x.min(second.x);
        let top = first.y.min(second.y);
        let rect_w = first.x.abs_diff(second.x);
        let rect_h = first.y.abs_diff(second.y);
        if !inside_signed(
            destination,
            LightningGdiSignedRect {
                x: left,
                y: top,
                width: rect_w,
                height: rect_h,
            },
        ) {
            return false;
        }
    }
    true
}

pub fn raster_source_view(
    operands: &LightningGdiRasterOperands,
    canvas_width: u32,
    canvas_height: u32,
) -> Option<RasterSourceView> {
    let legacy = operands.version == LIGHTNING_GDI_RASTER_LEGACY_VERSION;
    let guarded = (operands.raster_flags & LIGHTNING_GDI_RASTER_GUARDED_SOURCE) != 0;
    let mirror_x = (operands.raster_flags & LIGHTNING_GDI_RASTER_MIRROR_X) != 0;
    let mirror_y = (operands.raster_flags & LIGHTNING_GDI_RASTER_MIRROR_Y) != 0;
    let invalid_left = (operands.raster_flags & LIGHTNING_GDI_RASTER_INVALID_LEFT) != 0;
    let invalid_top = (operands.raster_flags & LIGHTNING_GDI_RASTER_INVALID_TOP) != 0;
    let rect = operands.source_rect;

    if operands.size as usize != LIGHTNING_GDI_RASTER_BYTES
        || (operands.version != LIGHTNING_GDI_RASTER_VERSION && !legacy)
        || (operands.raster_flags & !LIGHTNING_GDI_RASTER_FLAGS) != 0
        || (legacy
            && (operands.raster_flags != 0
                || operands.color_key != 0
                || operands.constant_alpha != 0))
        || rect.width == 0
        || rect.height == 0
        || rect.width > LIGHTNING_GDI_MAX_DIMENSION
        || rect.height > LIGHTNING_GDI_MAX_DIMENSION
        || (guarded
            && ((!mirror_x && !mirror_y)
                || operands.stretch_mode != LIGHTNING_GDI_STRETCH_COLORONCOLOR
                || (operands.raster_flags
                    & (LIGHTNING_GDI_RASTER_ALPHA_BLEND | LIGHTNING_GDI_RASTER_COLOR_KEY))
                    != 0))
        || (invalid_left && (!guarded || !mirror_x))
        || (invalid_top && (!guarded || !mirror_y))
    {
        return None;
    }

    let prefix_x = u32::from(guarded && mirror_x);
    let prefix_y = u32::from(guarded && mirror_y);
    let physical_width = rect.width + prefix_x;
    let physical_height = rect.height + prefix_y;
    let mut candidate = RasterSourceView {
        physical_width,
        physical_height,
        logical_rect: LightningDisplayRect {
            x: prefix_x,
            y: prefix_y,
            width: rect.width,
            height: rect.height,
        },
        valid_rect: LightningDisplayRect {
            x: 0,
            y: 0,
            width: physical_width,
            height: physical_height,
        },
        screen_rect: LightningDisplayRect::default(),
    };

    if operands.source_kind == LIGHTNING_GDI_ROP_SOURCE_SCREEN {
        if invalid_left
            || invalid_top
            || !valid_rectangle(rect, canvas_width, canvas_height)
            || !empty_span(operands.source_offset, operands.source_bytes, operands.source_stride)
        {
            return None;
        }
        let available_left = if rect.x != 0 { prefix_x } else { 0 };
        let available_top = if rect.y != 0 { prefix_y } else { 0 };
        candidate.screen_rect = LightningDisplayRect {
            x: rect.x - available_left,
            y: rect.y - available_top,
            width: rect.width + available_left,
            height: rect.height + available_top,
        };
        candidate.valid_rect = LightningDisplayRect {
            x: prefix_x - available_left,
            y: prefix_y - available_top,
            width: candidate.screen_rect.width,
            height: candidate.screen_rect.height,
        };
    } else if operands.source_kind == LIGHTNING_GDI_ROP_SOURCE_UPLOAD {
        let row = physical_width as u64 * LIGHTNING_GDI_PIXEL_BYTES as u64;
        let bytes = row * physical_height as u64;
        if rect.x != prefix_x
            || rect.y != prefix_y
            || row != operands.source_stride as u64
            || bytes != operands.source_bytes as u64
            || bytes == 0
            || bytes > LIGHTNING_GDI_MAX_PIXEL_BYTES as u64
        {
            return None;
        }
        candidate.valid_rect.x = if invalid_left { prefix_x } else { 0 };
        candidate.valid_rect.y = if invalid_top { prefix_y } else { 0 };
        candidate.valid_rect.width -= candidate.valid_rect.x;
        candidate.valid_rect.height -= candidate.valid_rect.y;
    } else {
        return None;
    }
    Some(candidate)
}

pub fn raster_clip_mapping(
    operands: &LightningGdiRasterOperands,
    clip: LightningDisplayRect,
) -> Option<StretchMapping> {
    let view = raster_source_view(
        operands,
        LIGHTNING_GDI_MAX_DIMENSION,
        LIGHTNING_GDI_MAX_DIMENSION,
    )?;
    let source = view.logical_rect;
    let mut output = coloroncolor_clip_mapping(
        operands.original_destination,
        LightningDisplayRect {
            x: 0,
            y: 0,
            width: source.width,
            height: source.height,
        },
        clip,
    )?;
    output.source.x += source.x;
    output.source.y += source.y;
    if (operands.raster_flags & LIGHTNING_GDI_RASTER_ALPHA_BLEND) != 0 {
        let original = operands.original_destination;
        let right_distance =
            clip.x as i64 + clip.width as i64 - (original.x as i64 + original.width as i64);
        let bottom_distance =
            clip.y as i64 + clip.height as i64 - (original.y as i64 + original.height as i64);
        let right = source.x as i64
            + source.width as i64
            + right_distance * source.width as i64 / original.width as i64;
        let bottom = source.y as i64
            + source.height as i64
            + bottom_distance * source.height as i64 / original.height as i64;
        if right < output.source.x as i64
            || bottom < output.source.y as i64
            || right > source.x as i64 + source.width as i64
            || bottom > source.y as i64 + source.height as i64
        {
            return None;
        }
        output.source.width = (right - output.source.x as i64) as u32;
        output.source.height = (bottom - output.source.y as i64) as u32;
    }
    if ((operands.raster_flags & LIGHTNING_GDI_RASTER_MIRROR_X) != 0
        && output.source.width == 0
        && output.source.x == 0)
        || ((operands.raster_flags & LIGHTNING_GDI_RASTER_MIRROR_Y) != 0
            && output.source.height == 0
            && output.source.y == 0)
    {
        return None;
    }
    Some(output)
}

pub fn validate_raster_inputs(
    width: u32,
    height: u32,
    destination: LightningDisplayRect,
    operands: &LightningGdiRasterOperands,
    payload_bytes: u32,
    source_width: u32,
    source_height: u32,
) -> bool {
    if !valid_rectangle(destination, width, height)
        || operands.size as usize != LIGHTNING_GDI_RASTER_BYTES
        || (operands.version != LIGHTNING_GDI_RASTER_VERSION
            && operands.version != LIGHTNING_GDI_RASTER_LEGACY_VERSION)
        || payload_bytes > LIGHTNING_GDI_MAX_PIXEL_BYTES
        || operands.foreground_rop > 255
        || operands.background_rop > 255
        || (operands.stretch_mode != LIGHTNING_GDI_STRETCH_NONE
            && operands.stretch_mode != LIGHTNING_GDI_STRETCH_COLORONCOLOR)
        || (operands.raster_flags & !LIGHTNING_GDI_RASTER_FLAGS) != 0
    {
        return false;
    }
    let legacy = operands.version == LIGHTNING_GDI_RASTER_LEGACY_VERSION;
    let keyed = (operands.raster_flags & LIGHTNING_GDI_RASTER_COLOR_KEY) != 0;
    let alpha = (operands.raster_flags & LIGHTNING_GDI_RASTER_ALPHA_BLEND) != 0;
    let mirrored = (operands.raster_flags
        & (LIGHTNING_GDI_RASTER_MIRROR_X | LIGHTNING_GDI_RASTER_MIRROR_Y))
        != 0;
    let source_mask = keyed
        && operands.mask_kind == LIGHTNING_GDI_MASK_MONO1
        && operands.mask_space == LIGHTNING_GDI_MASK_SPACE_SOURCE;
    if (legacy
        && (operands.raster_flags != 0 || operands.color_key != 0 || operands.constant_alpha != 0))
        || (keyed && alpha)
        || (!keyed && operands.color_key != 0)
        || operands.color_key > 0x00ff_ffff
        || (!alpha
            && (operands.constant_alpha != 0
                || (operands.raster_flags
                    & (LIGHTNING_GDI_RASTER_SOURCE_ALPHA | LIGHTNING_GDI_RASTER_SOURCE_32BPP))
                    != 0))
        || operands.constant_alpha > 255
        || (source_mask && operands.color_key != 0)
        || ((operands.raster_flags & LIGHTNING_GDI_RASTER_SOURCE_ALPHA) != 0
            && (operands.raster_flags & LIGHTNING_GDI_RASTER_SOURCE_32BPP) == 0)
    {
        return false;
    }
    if (keyed || alpha)
        && (operands.foreground_rop != 0xcc
            || operands.background_rop != 0xcc
            || (operands.mask_kind != LIGHTNING_GDI_MASK_NONE && !source_mask))
    {
        return false;
    }

    let source =
        rop3_uses_source(operands.foreground_rop) || rop3_uses_source(operands.background_rop);
    let pattern =
        rop3_uses_pattern(operands.foreground_rop) || rop3_uses_pattern(operands.background_rop);
    let stretch = operands.stretch_mode == LIGHTNING_GDI_STRETCH_COLORONCOLOR;
    let stretch_mask = stretch
        && !keyed
        && !alpha
        && operands.mask_kind == LIGHTNING_GDI_MASK_MONO1
        && operands.mask_space == LIGHTNING_GDI_MASK_SPACE_DESTINATION
        && operands.background_rop == 0xaa;
    if (mirrored
        || (operands.raster_flags
            & (LIGHTNING_GDI_RASTER_GUARDED_SOURCE
                | LIGHTNING_GDI_RASTER_INVALID_LEFT
                | LIGHTNING_GDI_RASTER_INVALID_TOP))
            != 0)
        && (!source || !stretch)
    {
        return false;
    }
    if stretch {
        if !source
            || (operands.mask_kind != LIGHTNING_GDI_MASK_NONE && !source_mask && !stretch_mask)
            || !inside_signed(destination, operands.original_destination)
        {
            return false;
        }
    } else if operands.original_destination != LightningGdiSignedRect::default() {
        return false;
    }

    let mut end = 0u32;
    if !source {
        if operands.source_kind != LIGHTNING_GDI_ROP_SOURCE_NONE
            || !empty_rect(operands.source_rect)
            || !empty_span(operands.source_offset, operands.source_bytes, operands.source_stride)
        {
            return false;
        }
    } else {
        let rect = operands.source_rect;
        if !stretch && (rect.width != destination.width || rect.height != destination.height) {
            return false;
        }
        let Some(view) = raster_source_view(operands, source_width, source_height) else {
            return false;
        };
        if operands.source_kind == LIGHTNING_GDI_ROP_SOURCE_UPLOAD
            && !span(
                operands.source_offset,
                operands.source_bytes,
                operands.source_stride,
                view.physical_width * LIGHTNING_GDI_PIXEL_BYTES,
                view.physical_height,
                &mut end,
            )
        {
            return false;
        }
    }

    if operands.mask_kind == LIGHTNING_GDI_MASK_NONE {
        if operands.mask_space != LIGHTNING_GDI_MASK_SPACE_NONE
            || operands.mask_width != 0
            || operands.mask_height != 0
            || !empty_span(operands.mask_offset, operands.mask_bytes, operands.mask_stride)
            || operands.foreground_rop != operands.background_rop
        {
            return false;
        }
    } else {
        if operands.mask_kind != LIGHTNING_GDI_MASK_MONO1
            && operands.mask_kind != LIGHTNING_GDI_MASK_COVERAGE8
        {
            return false;
        }
        let mask_width = if source_mask {
            operands.source_rect.width
        } else {
            destination.width
        };
        let mask_height = if source_mask {
            operands.source_rect.height
        } else {
            destination.height
        };
        if (!source_mask && operands.mask_space != LIGHTNING_GDI_MASK_SPACE_DESTINATION)
            || operands.mask_width != mask_width
            || operands.mask_height != mask_height
        {
            return false;
        }
        let row = if operands.mask_kind == LIGHTNING_GDI_MASK_MONO1 {
            operands.mask_width.div_ceil(32) * 4
        } else {
            operands.mask_width.div_ceil(4) * 4
        };
        if !span(
            operands.mask_offset,
            operands.mask_bytes,
            operands.mask_stride,
            row,
            operands.mask_height,
            &mut end,
        ) {
            return false;
        }
        if operands.mask_kind == LIGHTNING_GDI_MASK_COVERAGE8
            && (operands.source_kind != LIGHTNING_GDI_ROP_SOURCE_NONE
                || operands.pattern_kind != LIGHTNING_GDI_PATTERN_SOLID
                || operands.foreground_rop != 0xf0
                || operands.background_rop != 0xaa)
        {
            return false;
        }
    }

    let empty_tile = operands.pattern_width == 0
        && operands.pattern_height == 0
        && operands.pattern_origin_x == 0
        && operands.pattern_origin_y == 0
        && empty_span(operands.pattern_offset, operands.pattern_bytes, operands.pattern_stride);
    if !pattern {
        if operands.pattern_kind != LIGHTNING_GDI_PATTERN_NONE
            || operands.solid_color != 0
            || !empty_tile
        {
            return false;
        }
    } else if operands.pattern_kind == LIGHTNING_GDI_PATTERN_SOLID {
        if !empty_tile {
            return false;
        }
    } else if operands.pattern_kind == LIGHTNING_GDI_PATTERN_TILE {
        if operands.solid_color != 0 {
            return false;
        }
        let Some((row, _)) = packed_transfer_size(operands.pattern_width, operands.pattern_height)
        else {
            return false;
        };
        if !span(
            operands.pattern_offset,
            operands.pattern_bytes,
            operands.pattern_stride,
            row,
            operands.pattern_height,
            &mut end,
        ) {
            return false;
        }
    } else {
        return false;
    }

    if stretch && raster_clip_mapping(operands, destination).is_none() {
        return false;
    }
    end == payload_bytes
}

fn read_raster(bytes: &[u8]) -> Option<LightningGdiRasterOperands> {
    let mut w = [0u32; LIGHTNING_GDI_RASTER_BYTES / 4];
    for (i, slot) in w.iter_mut().enumerate() {
        *slot = read_u32_le(bytes, LIGHTNING_GDI_COMMAND_BYTES + i * 4)?;
    }
    Some(LightningGdiRasterOperands {
        size: w[0],
        version: w[1],
        source_kind: w[2],
        pattern_kind: w[3],
        source_rect: LightningDisplayRect {
            x: w[4],
            y: w[5],
            width: w[6],
            height: w[7],
        },
        source_offset: w[8],
        source_bytes: w[9],
        source_stride: w[10],
        mask_kind: w[11],
        mask_space: w[12],
        mask_offset: w[13],
        mask_bytes: w[14],
        mask_stride: w[15],
        mask_width: w[16],
        mask_height: w[17],
        pattern_width: w[18],
        pattern_height: w[19],
        pattern_origin_x: w[20] as i32,
        pattern_origin_y: w[21] as i32,
        pattern_offset: w[22],
        pattern_bytes: w[23],
        pattern_stride: w[24],
        solid_color: w[25],
        foreground_rop: w[26],
        background_rop: w[27],
        stretch_mode: w[28],
        raster_flags: w[29],
        color_key: w[30],
        constant_alpha: w[31],
        original_destination: LightningGdiSignedRect {
            x: w[32] as i32,
            y: w[33] as i32,
            width: w[34],
            height: w[35],
        },
    })
}

fn read_gradient(bytes: &[u8]) -> Option<LightningGdiGradientOperands> {
    let mut w = [0u32; LIGHTNING_GDI_GRADIENT_BYTES / 4];
    for (i, slot) in w.iter_mut().enumerate() {
        *slot = read_u32_le(bytes, LIGHTNING_GDI_COMMAND_BYTES + i * 4)?;
    }
    let mut vertices = [LightningGdiGradientVertex::default(); 3];
    for (i, v) in vertices.iter_mut().enumerate() {
        let base = 4 + i * 4;
        *v = LightningGdiGradientVertex {
            x: w[base] as i32,
            y: w[base + 1] as i32,
            red_green: w[base + 2],
            blue: w[base + 3],
        };
    }
    Some(LightningGdiGradientOperands {
        size: w[0],
        version: w[1],
        mode: w[2],
        reserved: w[3],
        vertices,
        origin_x: w[16] as i32,
        origin_y: w[17] as i32,
        extents: LightningGdiSignedRect {
            x: w[18] as i32,
            y: w[19] as i32,
            width: w[20],
            height: w[21],
        },
    })
}

fn read_external(bytes: &[u8]) -> Option<LightningGdiExternalImage> {
    let base = LIGHTNING_GDI_COMMAND_BYTES;
    Some(LightningGdiExternalImage {
        size: read_u32_le(bytes, base)?,
        version: read_u32_le(bytes, base + 4)?,
        context: read_u64_le(bytes, base + 8)?,
        resource: read_u64_le(bytes, base + 16)?,
        lease: read_u64_le(bytes, base + 24)?,
        width: read_u32_le(bytes, base + 32)?,
        height: read_u32_le(bytes, base + 36)?,
        stride: read_u32_le(bytes, base + 40)?,
        offset: read_u32_le(bytes, base + 44)?,
    })
}

pub fn decode_command(metadata: &[u8]) -> Result<Command, GdiStatus> {
    if metadata.len() < LIGHTNING_GDI_COMMAND_BYTES {
        return Err(GdiStatus::BadPacket);
    }
    let header = LightningGdiCommand {
        magic: read_u32_le(metadata, 0).ok_or(GdiStatus::BadPacket)?,
        version: read_u32_le(metadata, 4).ok_or(GdiStatus::BadPacket)?,
        opcode: read_u32_le(metadata, 8).ok_or(GdiStatus::BadPacket)?,
        flags: read_u32_le(metadata, 12).ok_or(GdiStatus::BadPacket)?,
        mode_generation: read_u32_le(metadata, 16).ok_or(GdiStatus::BadPacket)?,
        epoch: read_u32_le(metadata, 20).ok_or(GdiStatus::BadPacket)?,
        sequence: read_u32_le(metadata, 24).ok_or(GdiStatus::BadPacket)?,
        reference: read_u32_le(metadata, 28).ok_or(GdiStatus::BadPacket)?,
        destination: read_rect(metadata, 32).ok_or(GdiStatus::BadPacket)?,
        source_x: read_u32_le(metadata, 48).ok_or(GdiStatus::BadPacket)?,
        source_y: read_u32_le(metadata, 52).ok_or(GdiStatus::BadPacket)?,
        color: read_u32_le(metadata, 56).ok_or(GdiStatus::BadPacket)?,
        constant_alpha: read_u32_le(metadata, 60).ok_or(GdiStatus::BadPacket)?,
        clip_count: read_u32_le(metadata, 64).ok_or(GdiStatus::BadPacket)?,
        pixel_bytes: read_u32_le(metadata, 68).ok_or(GdiStatus::BadPacket)?,
        batch: read_rect(metadata, 72).ok_or(GdiStatus::BadPacket)?,
        metadata_bytes: read_u32_le(metadata, 88).ok_or(GdiStatus::BadPacket)?,
        surfaces: read_u32_le(metadata, 92).ok_or(GdiStatus::BadPacket)?,
    };

    let expected_metadata =
        metadata_size(header.opcode, header.clip_count).ok_or(GdiStatus::BadPacket)?;
    if header.magic != LIGHTNING_GDI_MAGIC
        || header.version != LIGHTNING_GDI_VERSION
        || (header.surfaces & !LIGHTNING_GDI_SURFACE_SELECTORS) != 0
        || header.clip_count as usize > LIGHTNING_GDI_MAX_RECTS
        || header.metadata_bytes as usize != metadata.len()
        || metadata.len() != expected_metadata as usize
    {
        return Err(GdiStatus::BadPacket);
    }

    let mut out = Command {
        header,
        ..Command::default()
    };
    if header.opcode == LIGHTNING_GDI_RASTER {
        out.raster = read_raster(metadata).ok_or(GdiStatus::BadPacket)?;
    } else if header.opcode == LIGHTNING_GDI_GRADIENT {
        out.gradient = read_gradient(metadata).ok_or(GdiStatus::BadPacket)?;
    } else if header.opcode == LIGHTNING_GDI_EXTERNAL_IMAGE {
        out.external = read_external(metadata).ok_or(GdiStatus::BadPacket)?;
    }

    let clip_offset = metadata.len() - header.clip_count as usize * LIGHTNING_GDI_CLIP_BYTES;
    for i in 0..header.clip_count as usize {
        out.clips[i] = read_rect(metadata, clip_offset + i * LIGHTNING_GDI_CLIP_BYTES)
            .ok_or(GdiStatus::BadPacket)?;
    }
    Ok(out)
}

pub fn surface_extent_bytes(width: u32, height: u32) -> Option<u64> {
    if width == 0
        || height == 0
        || width > LIGHTNING_GDI_MAX_DIMENSION
        || height > LIGHTNING_GDI_MAX_DIMENSION
    {
        return None;
    }
    Some(width as u64 * height as u64 * LIGHTNING_GDI_PIXEL_BYTES as u64)
}

pub fn validate_command(
    command: &Command,
    mode: Mode,
    surfaces: Option<&SurfaceTable>,
) -> GdiStatus {
    let header = &command.header;
    let Some(expected_metadata) = metadata_size(header.opcode, header.clip_count) else {
        return GdiStatus::BadPacket;
    };
    if !valid_mode(mode)
        || header.magic != LIGHTNING_GDI_MAGIC
        || header.version != LIGHTNING_GDI_VERSION
        || (header.surfaces & !LIGHTNING_GDI_SURFACE_SELECTORS) != 0
        || header.clip_count as usize > LIGHTNING_GDI_MAX_RECTS
        || header.metadata_bytes != expected_metadata
    {
        return GdiStatus::BadPacket;
    }
    if header.mode_generation != mode.generation || header.epoch != mode.epoch {
        return GdiStatus::StaleMode;
    }
    if header.sequence == 0 {
        return GdiStatus::BadSequence;
    }

    let target = target_surface(header.surfaces) as usize;
    let source = source_surface(header.surfaces) as usize;
    if header.surfaces != 0 && surfaces.is_none() {
        return GdiStatus::BadPacket;
    }
    if target >= LIGHTNING_GDI_MAX_SURFACES || source >= LIGHTNING_GDI_MAX_SURFACES {
        return GdiStatus::BadPacket;
    }
    let creating = header.opcode == LIGHTNING_GDI_SURFACE_CREATE;
    let live = |id: usize| -> bool {
        id == 0
            || surfaces.is_some_and(|s| s.extents[id].width != 0 && s.extents[id].height != 0)
    };
    if (!creating && !live(target)) || !live(source) {
        return GdiStatus::BadPacket;
    }
    let (width, height) = if target == 0 || creating {
        (mode.width, mode.height)
    } else {
        let e = surfaces.unwrap().extents[target];
        (e.width, e.height)
    };
    let (source_width, source_height) = if source == 0 {
        (mode.width, mode.height)
    } else {
        let e = surfaces.unwrap().extents[source];
        (e.width, e.height)
    };

    let source_zero = header.source_x == 0 && header.source_y == 0;
    let extra_zero = header.color == 0 && header.constant_alpha == 0;

    if matches!(
        header.opcode,
        LIGHTNING_GDI_BIND
            | LIGHTNING_GDI_FENCE
            | LIGHTNING_GDI_BEGIN_GROUP
            | LIGHTNING_GDI_END_GROUP
    ) {
        let geometry = if header.opcode == LIGHTNING_GDI_BIND {
            full_canvas(header.destination, mode)
        } else {
            empty_rect(header.destination)
        };
        let reference = match header.opcode {
            LIGHTNING_GDI_BEGIN_GROUP => header.reference == header.sequence,
            LIGHTNING_GDI_END_GROUP => header.reference != 0,
            _ => header.reference == 0,
        };
        return if geometry
            && header.surfaces == 0
            && header.flags == 0
            && reference
            && source_zero
            && extra_zero
            && header.clip_count == 0
            && header.pixel_bytes == 0
            && empty_rect(header.batch)
        {
            GdiStatus::Validated
        } else {
            GdiStatus::BadPacket
        };
    }

    if creating || header.opcode == LIGHTNING_GDI_SURFACE_DESTROY {
        let extent = header.destination.x == 0
            && header.destination.y == 0
            && header.destination.width != 0
            && header.destination.height != 0
            && header.destination.width <= mode.width
            && header.destination.height <= mode.height
            && (creating
                || (header.destination.width == width && header.destination.height == height));
        return if surfaces.is_some()
            && target != 0
            && source == 0
            && extent
            && header.flags == 0
            && header.reference == 0
            && source_zero
            && extra_zero
            && header.clip_count == 0
            && header.pixel_bytes == 0
            && empty_rect(header.batch)
        {
            GdiStatus::Validated
        } else {
            GdiStatus::BadPacket
        };
    }

    let screen_source = header.opcode == LIGHTNING_GDI_COPY
        || (header.opcode == LIGHTNING_GDI_ROP3 && header.flags == LIGHTNING_GDI_ROP_SOURCE_SCREEN)
        || (header.opcode == LIGHTNING_GDI_RASTER
            && command.raster.source_kind == LIGHTNING_GDI_ROP_SOURCE_SCREEN);
    if (source != 0 && !screen_source)
        || (header.opcode == LIGHTNING_GDI_EXTERNAL_IMAGE && header.surfaces != 0)
    {
        return GdiStatus::BadPacket;
    }

    let clips = &command.clips[..header.clip_count as usize];
    if !validate_clip_batch(width, height, header.destination, clips) {
        return GdiStatus::BadPacket;
    }

    match header.opcode {
        LIGHTNING_GDI_EXTERNAL_IMAGE => {
            if (header.flags & !LIGHTNING_GDI_EXTERNAL_REPLACEABLE) == 0
                && header.reference == 0
                && extra_zero
                && header.pixel_bytes == 0
                && empty_rect(header.batch)
                && validate_external_image(
                    mode.width,
                    mode.height,
                    header.destination,
                    header.source_x,
                    header.source_y,
                    &command.external,
                )
            {
                GdiStatus::Validated
            } else {
                GdiStatus::BadPacket
            }
        }
        LIGHTNING_GDI_GRADIENT => {
            if header.flags == 0
                && header.reference == 0
                && source_zero
                && extra_zero
                && header.pixel_bytes == 0
                && empty_rect(header.batch)
                && validate_gradient_inputs(width, height, header.destination, &command.gradient)
            {
                GdiStatus::Validated
            } else {
                GdiStatus::BadPacket
            }
        }
        LIGHTNING_GDI_RASTER => {
            if header.flags != 0
                || header.reference != 0
                || !source_zero
                || !extra_zero
                || !empty_rect(header.batch)
                || !validate_raster_inputs(
                    width,
                    height,
                    header.destination,
                    &command.raster,
                    header.pixel_bytes,
                    source_width,
                    source_height,
                )
            {
                return GdiStatus::BadPacket;
            }
            if command.raster.stretch_mode != LIGHTNING_GDI_STRETCH_NONE {
                for &clip in clips {
                    if raster_clip_mapping(&command.raster, clip).is_none() {
                        return GdiStatus::BadPacket;
                    }
                }
            }
            GdiStatus::Validated
        }
        LIGHTNING_GDI_ROP3 => {
            if header.reference == 0
                && empty_rect(header.batch)
                && validate_rop3_inputs(
                    width,
                    height,
                    header.destination,
                    header.source_x,
                    header.source_y,
                    header.flags,
                    header.color,
                    header.constant_alpha,
                    header.pixel_bytes,
                    source_width,
                    source_height,
                )
            {
                GdiStatus::Validated
            } else {
                GdiStatus::BadPacket
            }
        }
        LIGHTNING_GDI_FILL => {
            if header.flags == 0
                && header.reference == 0
                && source_zero
                && header.constant_alpha == 0
                && header.pixel_bytes == 0
                && empty_rect(header.batch)
            {
                GdiStatus::Validated
            } else {
                GdiStatus::BadPacket
            }
        }
        LIGHTNING_GDI_COPY => {
            if header.flags == 0
                && header.reference == 0
                && extra_zero
                && header.pixel_bytes == 0
                && empty_rect(header.batch)
                && valid_rectangle(
                    LightningDisplayRect {
                        x: header.source_x,
                        y: header.source_y,
                        width: header.destination.width,
                        height: header.destination.height,
                    },
                    source_width,
                    source_height,
                )
            {
                GdiStatus::Validated
            } else {
                GdiStatus::BadPacket
            }
        }
        LIGHTNING_GDI_UPLOAD | LIGHTNING_GDI_BLEND_UPLOAD | LIGHTNING_GDI_READBACK => {
            let Some((_, total_bytes)) =
                packed_transfer_size(header.destination.width, header.destination.height)
            else {
                return GdiStatus::BadPacket;
            };
            if !source_zero || header.pixel_bytes != total_bytes {
                return GdiStatus::BadPacket;
            }
            if header.opcode == LIGHTNING_GDI_UPLOAD {
                let allowed = LIGHTNING_GDI_UPLOAD_BEGIN | LIGHTNING_GDI_UPLOAD_END;
                let one_chunk =
                    (header.flags & allowed) == allowed && header.destination == header.batch;
                if (header.flags & !allowed) == 0
                    && extra_zero
                    && header.reference != 0
                    && valid_rectangle(header.batch, width, height)
                    && inside(header.destination, header.batch)
                    && header.destination.x == header.batch.x
                    && header.destination.width == header.batch.width
                    && (header.clip_count == 0 || one_chunk)
                {
                    GdiStatus::Validated
                } else {
                    GdiStatus::BadPacket
                }
            } else if header.opcode == LIGHTNING_GDI_BLEND_UPLOAD {
                let allowed = LIGHTNING_GDI_SOURCE_ALPHA | LIGHTNING_GDI_SOURCE_32BPP;
                if (header.flags & !allowed) == 0
                    && ((header.flags & LIGHTNING_GDI_SOURCE_ALPHA) == 0
                        || (header.flags & LIGHTNING_GDI_SOURCE_32BPP) != 0)
                    && header.constant_alpha <= 255
                    && header.reference == 0
                    && header.color == 0
                    && empty_rect(header.batch)
                {
                    GdiStatus::Validated
                } else {
                    GdiStatus::BadPacket
                }
            } else if header.flags == 0
                && extra_zero
                && header.clip_count == 0
                && empty_rect(header.batch)
            {
                GdiStatus::Validated
            } else {
                GdiStatus::BadPacket
            }
        }
        _ => GdiStatus::Unsupported,
    }
}

pub struct FillBatch {
    mode: Mode,
    destination: LightningDisplayRect,
    clips: [LightningDisplayRect; LIGHTNING_GDI_MAX_RECTS],
    clip_count: usize,
    command_count: u32,
    color: u32,
    last_sequence: u32,
}

impl Default for FillBatch {
    fn default() -> Self {
        Self {
            mode: Mode::default(),
            destination: LightningDisplayRect::default(),
            clips: [LightningDisplayRect::default(); LIGHTNING_GDI_MAX_RECTS],
            clip_count: 0,
            command_count: 0,
            color: 0,
            last_sequence: 0,
        }
    }
}

impl FillBatch {
    pub fn configure(&mut self, mode: Mode) -> bool {
        *self = Self::default();
        if !valid_mode(mode) {
            return false;
        }
        self.mode = mode;
        true
    }

    pub fn append(&mut self, command: &Command) -> bool {
        let header = &command.header;
        if header.opcode != LIGHTNING_GDI_FILL
            || validate_command(command, self.mode, None) != GdiStatus::Validated
            || (self.command_count != 0
                && (header.color != self.color
                    || self.last_sequence == u32::MAX
                    || header.sequence != self.last_sequence + 1))
        {
            return false;
        }
        let added = if header.clip_count == 0 {
            1
        } else {
            header.clip_count as usize
        };
        if added > LIGHTNING_GDI_MAX_RECTS - self.clip_count {
            return false;
        }
        for i in 0..added {
            let rect = if header.clip_count == 0 {
                header.destination
            } else {
                command.clips[i]
            };
            for &old in &self.clips[..self.clip_count] {
                if overlaps(rect, old) {
                    return false;
                }
            }
        }
        for i in 0..added {
            let rect = if header.clip_count == 0 {
                header.destination
            } else {
                command.clips[i]
            };
            if self.clip_count == 0 {
                self.destination = rect;
            } else {
                let left = rect.x.min(self.destination.x);
                let top = rect.y.min(self.destination.y);
                let right = (rect.x + rect.width).max(self.destination.x + self.destination.width);
                let bottom =
                    (rect.y + rect.height).max(self.destination.y + self.destination.height);
                self.destination = LightningDisplayRect {
                    x: left,
                    y: top,
                    width: right - left,
                    height: bottom - top,
                };
            }
            self.clips[self.clip_count] = rect;
            self.clip_count += 1;
        }
        self.color = header.color;
        self.last_sequence = header.sequence;
        self.command_count += 1;
        true
    }

    pub fn destination(&self) -> LightningDisplayRect {
        self.destination
    }

    pub fn clips(&self) -> &[LightningDisplayRect] {
        &self.clips[..self.clip_count]
    }

    #[allow(dead_code)]
    pub fn command_count(&self) -> u32 {
        self.command_count
    }

    pub fn color(&self) -> u32 {
        self.color
    }
}

#[derive(Clone, Copy, Default)]
struct PendingEntry {
    sequence: u32,
    ticket: u64,
}

#[derive(Clone, Copy)]
pub struct CanvasState {
    mode: Mode,
    pending: [PendingEntry; LIGHTNING_GDI_MAX_PENDING_FENCES],
    head: usize,
    count: usize,
    accepted: u32,
    completed: u32,
    revision: u32,
    baseline_sequence: u32,
    last_ticket: u64,
    upload_batch: LightningDisplayRect,
    upload_reference: u32,
    upload_next_y: u32,
    group_reference: u32,
    group_end_sequence: u32,
    upload_surfaces: u32,
    surfaces: SurfaceTable,
    surface_bytes: u64,
    surface_count: u32,
    upload_open: bool,
    baseline_accepted: bool,
    group_open: bool,
    poisoned: bool,
}

impl Default for CanvasState {
    fn default() -> Self {
        Self {
            mode: Mode::default(),
            pending: [PendingEntry::default(); LIGHTNING_GDI_MAX_PENDING_FENCES],
            head: 0,
            count: 0,
            accepted: 0,
            completed: 0,
            revision: 0,
            baseline_sequence: 0,
            last_ticket: 0,
            upload_batch: LightningDisplayRect::default(),
            upload_reference: 0,
            upload_next_y: 0,
            group_reference: 0,
            group_end_sequence: 0,
            upload_surfaces: 0,
            surfaces: SurfaceTable::default(),
            surface_bytes: 0,
            surface_count: 0,
            upload_open: false,
            baseline_accepted: false,
            group_open: false,
            poisoned: false,
        }
    }
}

impl CanvasState {
    pub fn configure(&mut self, mode: Mode) -> GdiStatus {
        if self.poisoned {
            return GdiStatus::GpuFailure;
        }
        if self.count != 0 || self.upload_open || self.group_open {
            return GdiStatus::Busy;
        }
        if !valid_mode(mode) {
            return GdiStatus::BadPacket;
        }
        if self.mode.generation == mode.generation && self.mode.epoch == mode.epoch {
            return GdiStatus::StaleMode;
        }
        *self = Self::default();
        self.mode = mode;
        GdiStatus::Validated
    }

    pub fn next_sequence(&self) -> u32 {
        if self.accepted == u32::MAX {
            0
        } else {
            self.accepted + 1
        }
    }

    pub fn surface_live(&self, surface: u32) -> bool {
        let idx = surface as usize;
        idx != 0
            && idx < LIGHTNING_GDI_MAX_SURFACES
            && self.surfaces.extents[idx].width != 0
            && self.surfaces.extents[idx].height != 0
    }

    pub fn validate(&self, command: &Command) -> GdiStatus {
        if self.poisoned {
            return GdiStatus::GpuFailure;
        }
        let status = validate_command(command, self.mode, Some(&self.surfaces));
        if status != GdiStatus::Validated {
            return status;
        }
        let header = &command.header;
        if header.sequence != self.next_sequence() {
            return GdiStatus::BadSequence;
        }
        if self.count == LIGHTNING_GDI_MAX_PENDING_FENCES {
            return GdiStatus::Busy;
        }
        if self.accepted == 0 || header.opcode == LIGHTNING_GDI_BIND {
            return if self.accepted == 0 && header.opcode == LIGHTNING_GDI_BIND {
                GdiStatus::Validated
            } else {
                GdiStatus::BadSequence
            };
        }
        if self.upload_open && header.opcode != LIGHTNING_GDI_UPLOAD {
            return GdiStatus::BatchIncomplete;
        }
        if header.opcode == LIGHTNING_GDI_BEGIN_GROUP {
            if self.group_open {
                return GdiStatus::BatchIncomplete;
            }
            return if self.baseline_accepted {
                GdiStatus::Validated
            } else {
                GdiStatus::NotReady
            };
        }
        if header.opcode == LIGHTNING_GDI_END_GROUP {
            return if self.group_open && header.reference == self.group_reference {
                GdiStatus::Validated
            } else {
                GdiStatus::BatchIncomplete
            };
        }
        if header.opcode == LIGHTNING_GDI_UPLOAD {
            let first = (header.flags & LIGHTNING_GDI_UPLOAD_BEGIN) != 0;
            let last = (header.flags & LIGHTNING_GDI_UPLOAD_END) != 0;
            if first {
                if self.upload_open
                    || header.reference != header.sequence
                    || header.destination.y != header.batch.y
                {
                    return GdiStatus::BatchIncomplete;
                }
                if !self.baseline_accepted
                    && (!full_canvas(header.batch, self.mode) || header.clip_count != 0)
                {
                    return GdiStatus::NotReady;
                }
            } else if !self.upload_open
                || header.reference != self.upload_reference
                || header.surfaces != self.upload_surfaces
                || header.batch != self.upload_batch
                || header.destination.y != self.upload_next_y
            {
                return GdiStatus::BatchIncomplete;
            }
            let bottom = header.destination.y + header.destination.height;
            let batch_bottom = header.batch.y + header.batch.height;
            return if if last {
                bottom == batch_bottom
            } else {
                bottom < batch_bottom
            } {
                GdiStatus::Validated
            } else {
                GdiStatus::BatchIncomplete
            };
        }
        if !self.baseline_accepted {
            return GdiStatus::NotReady;
        }
        if header.opcode == LIGHTNING_GDI_READBACK && header.reference != self.revision {
            return GdiStatus::BadSequence;
        }
        if header.opcode == LIGHTNING_GDI_SURFACE_CREATE {
            if self.surface_live(target_surface(header.surfaces)) {
                return GdiStatus::BadPacket;
            }
            let Some(bytes) =
                surface_extent_bytes(header.destination.width, header.destination.height)
            else {
                return GdiStatus::BadPacket;
            };
            if bytes > LIGHTNING_GDI_MAX_SURFACE_BYTES - self.surface_bytes {
                return GdiStatus::NoMemory;
            }
        }
        GdiStatus::Validated
    }

    pub fn accepted(&mut self, command: &Command, owner_ticket: u64) -> GdiStatus {
        let status = self.validate(command);
        if status != GdiStatus::Validated {
            return status;
        }
        if owner_ticket == 0 || owner_ticket <= self.last_ticket {
            return GdiStatus::BadSequence;
        }
        let header = &command.header;
        let idx = (self.head + self.count) % LIGHTNING_GDI_MAX_PENDING_FENCES;
        self.pending[idx] = PendingEntry {
            sequence: header.sequence,
            ticket: owner_ticket,
        };
        self.count += 1;
        self.accepted = header.sequence;
        self.last_ticket = owner_ticket;

        if header.opcode == LIGHTNING_GDI_BEGIN_GROUP {
            self.group_open = true;
            self.group_reference = header.sequence;
        } else if header.opcode == LIGHTNING_GDI_END_GROUP {
            self.group_open = false;
            self.group_reference = 0;
            self.group_end_sequence = header.sequence;
        }

        if header.opcode == LIGHTNING_GDI_SURFACE_CREATE
            || header.opcode == LIGHTNING_GDI_SURFACE_DESTROY
        {
            let slot = target_surface(header.surfaces) as usize;
            let bytes =
                surface_extent_bytes(header.destination.width, header.destination.height)
                    .unwrap_or(0);
            if header.opcode == LIGHTNING_GDI_SURFACE_CREATE {
                self.surfaces.extents[slot] = SurfaceExtent {
                    width: header.destination.width,
                    height: header.destination.height,
                };
                self.surface_bytes += bytes;
                self.surface_count += 1;
            } else {
                self.surfaces.extents[slot] = SurfaceExtent::default();
                self.surface_bytes -= bytes;
                self.surface_count -= 1;
            }
        }

        if header.opcode == LIGHTNING_GDI_UPLOAD {
            if (header.flags & LIGHTNING_GDI_UPLOAD_BEGIN) != 0 {
                self.upload_batch = header.batch;
                self.upload_reference = header.reference;
                self.upload_surfaces = header.surfaces;
            }
            self.upload_next_y = header.destination.y + header.destination.height;
            self.upload_open = (header.flags & LIGHTNING_GDI_UPLOAD_END) == 0;
            if !self.upload_open && header.surfaces == 0 && full_canvas(header.batch, self.mode) {
                self.baseline_accepted = true;
                self.baseline_sequence = header.sequence;
            }
        }

        if matches!(
            header.opcode,
            LIGHTNING_GDI_FILL
                | LIGHTNING_GDI_COPY
                | LIGHTNING_GDI_UPLOAD
                | LIGHTNING_GDI_BLEND_UPLOAD
                | LIGHTNING_GDI_ROP3
                | LIGHTNING_GDI_RASTER
                | LIGHTNING_GDI_GRADIENT
                | LIGHTNING_GDI_EXTERNAL_IMAGE
        ) {
            self.revision = header.sequence;
        }
        GdiStatus::Validated
    }

    pub fn completed(&mut self, sequence: u32, owner_ticket: u64) -> GdiStatus {
        if self.count == 0
            || self.pending[self.head].sequence != sequence
            || self.pending[self.head].ticket != owner_ticket
        {
            return GdiStatus::BadSequence;
        }
        self.pending[self.head] = PendingEntry::default();
        self.head = (self.head + 1) % LIGHTNING_GDI_MAX_PENDING_FENCES;
        self.count -= 1;
        self.completed = sequence;
        GdiStatus::Validated
    }

    pub fn poison(&mut self) {
        self.poisoned = true;
    }

    pub fn retire_after_backend_release(&mut self) {
        *self = Self::default();
    }

    pub fn accepted_sequence(&self) -> u32 {
        self.accepted
    }

    pub fn completed_sequence(&self) -> u32 {
        self.completed
    }

    pub fn canvas_revision(&self) -> u32 {
        self.revision
    }

    #[allow(dead_code)]
    pub fn pending_count(&self) -> u32 {
        self.count as u32
    }

    pub fn poisoned(&self) -> bool {
        self.poisoned
    }

    #[allow(dead_code)]
    pub fn batch_open(&self) -> bool {
        self.upload_open
    }

    #[allow(dead_code)]
    pub fn group_open(&self) -> bool {
        self.group_open
    }

    pub fn readback_ready(&self) -> bool {
        !self.poisoned
            && self.baseline_accepted
            && !self.upload_open
            && self.completed >= self.baseline_sequence
            && self.completed >= self.revision
    }

    pub fn publication_ready(&self) -> bool {
        self.readback_ready() && !self.group_open && self.completed >= self.group_end_sequence
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    #[allow(dead_code)]
    pub fn surface_count(&self) -> u32 {
        self.surface_count
    }

    #[allow(dead_code)]
    pub fn surface_bytes(&self) -> u64 {
        self.surface_bytes
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LeasePhase {
    #[default]
    Free,
    AwaitingAcceptance,
    AwaitingCompletion,
    ReadbackReady,
    Quarantined,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TransferLease {
    mode: Mode,
    sequence: u32,
    readback: bool,
    phase: LeasePhase,
}

impl TransferLease {
    fn matches(&self, mode: Mode, sequence: u32) -> bool {
        self.mode == mode && self.sequence == sequence
    }

    pub fn reserve(&mut self, mode: Mode, sequence: u32, readback: bool) -> bool {
        if self.phase != LeasePhase::Free || !valid_mode(mode) || sequence == 0 {
            return false;
        }
        self.mode = mode;
        self.sequence = sequence;
        self.readback = readback;
        self.phase = LeasePhase::AwaitingAcceptance;
        true
    }

    pub fn accepted(&mut self, mode: Mode, sequence: u32) -> bool {
        if self.phase != LeasePhase::AwaitingAcceptance || !self.matches(mode, sequence) {
            return false;
        }
        if self.readback {
            self.phase = LeasePhase::AwaitingCompletion;
        } else {
            *self = Self::default();
        }
        true
    }

    #[allow(dead_code)]
    pub fn rejected(&mut self, mode: Mode, sequence: u32) -> bool {
        if self.phase != LeasePhase::AwaitingAcceptance || !self.matches(mode, sequence) {
            return false;
        }
        *self = Self::default();
        true
    }

    pub fn completed(&mut self, mode: Mode, sequence: u32) -> bool {
        if self.phase != LeasePhase::AwaitingCompletion || !self.matches(mode, sequence) {
            return false;
        }
        self.phase = LeasePhase::ReadbackReady;
        true
    }

    pub fn copied(&mut self, mode: Mode, sequence: u32) -> bool {
        if self.phase != LeasePhase::ReadbackReady || !self.matches(mode, sequence) {
            return false;
        }
        *self = Self::default();
        true
    }

    pub fn uncertain(&mut self) {
        self.phase = LeasePhase::Quarantined;
    }

    pub fn retire_after_backend_release(&mut self) {
        *self = Self::default();
    }

    pub fn phase(&self) -> LeasePhase {
        self.phase
    }
}

#[derive(Clone, Copy, Debug, Default)]
#[allow(dead_code)]
pub struct StripeCursor {
    rectangle: LightningDisplayRect,
    next_y: u32,
    rows: u32,
    valid: bool,
}

#[allow(dead_code)]
impl StripeCursor {
    pub fn begin(&mut self, rectangle: LightningDisplayRect, width: u32, height: u32) -> bool {
        *self = Self::default();
        if !valid_rectangle(rectangle, width, height) {
            return false;
        }
        self.rectangle = rectangle;
        self.next_y = rectangle.y;
        self.rows = LIGHTNING_GDI_MAX_PIXEL_BYTES / (rectangle.width * LIGHTNING_GDI_PIXEL_BYTES);
        self.valid = self.rows != 0;
        self.valid
    }

    pub fn current(&self) -> Option<LightningDisplayRect> {
        if !self.valid || self.done() {
            return None;
        }
        let remaining = self.rectangle.y + self.rectangle.height - self.next_y;
        Some(LightningDisplayRect {
            x: self.rectangle.x,
            y: self.next_y,
            width: self.rectangle.width,
            height: remaining.min(self.rows),
        })
    }

    pub fn advance(&mut self, confirmed: LightningDisplayRect) -> bool {
        let Some(expected) = self.current() else {
            return false;
        };
        if expected != confirmed {
            return false;
        }
        self.next_y += expected.height;
        true
    }

    pub fn done(&self) -> bool {
        self.valid && self.next_y == self.rectangle.y + self.rectangle.height
    }
}
