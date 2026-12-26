//! Module: lightning.display.present
//! Purpose: CPU partial-damage staging, paced completion, and independent cursor plane host.
//! Created: 2026-12-25
//! Architecture: Reuses `lightning_contracts::scanout` directly for geometry validation
//! and cursor conversion; zero raw guest pointers are retained across calls.

use crate::cadence::{DEFAULT_PERIOD_NS, MAXIMUM_CLOCK_NS, advance_deadline, refresh_period};
use crate::cursor_policy::{CursorFormat, CursorLayout, canvas_axis, exact_shape, viewport_axis};
use crate::types::{
    LIGHTNING_DISPLAY_BAD_COMMAND, LIGHTNING_DISPLAY_BAD_GEOMETRY, LIGHTNING_DISPLAY_BAD_RECT,
    LIGHTNING_DISPLAY_BAD_SEQUENCE, LIGHTNING_DISPLAY_BUSY, LIGHTNING_DISPLAY_CAPABILITIES,
    LIGHTNING_DISPLAY_DAMAGE, LIGHTNING_DISPLAY_DAMAGE_BYTES, LIGHTNING_DISPLAY_DISABLE,
    LIGHTNING_DISPLAY_FULL, LIGHTNING_DISPLAY_MAGIC, LIGHTNING_DISPLAY_MAX_PENDING_UPDATES,
    LIGHTNING_DISPLAY_MAX_RECTS, LIGHTNING_DISPLAY_MODE_REQUIRES_FULL, LIGHTNING_DISPLAY_NO_MEMORY,
    LIGHTNING_DISPLAY_OK, LIGHTNING_DISPLAY_PUBLICATION_FAILED, LIGHTNING_DISPLAY_RECT_BYTES,
    LIGHTNING_DISPLAY_REG_ACCEPTED_EPOCH, LIGHTNING_DISPLAY_REG_ACCEPTED_SEQ,
    LIGHTNING_DISPLAY_REG_CAPABILITIES, LIGHTNING_DISPLAY_REG_COMPLETED_EPOCH,
    LIGHTNING_DISPLAY_REG_COMPLETED_SEQ, LIGHTNING_DISPLAY_REG_EPOCH, LIGHTNING_DISPLAY_REG_MAGIC,
    LIGHTNING_DISPLAY_REG_RECT_COUNT, LIGHTNING_DISPLAY_REG_REFRESH_NS,
    LIGHTNING_DISPLAY_REG_RESULT, LIGHTNING_DISPLAY_REG_STATUS,
    LIGHTNING_DISPLAY_REG_SUBMITTED_SEQ, LIGHTNING_DISPLAY_REG_VERSION, LIGHTNING_DISPLAY_VERSION,
    LIGHTNING_SCANOUT_ACTIVE, LIGHTNING_SCANOUT_CURSOR_COLOR, LIGHTNING_SCANOUT_CURSOR_DEFINE,
    LIGHTNING_SCANOUT_CURSOR_HIDE, LIGHTNING_SCANOUT_CURSOR_MASKED_COLOR,
    LIGHTNING_SCANOUT_CURSOR_MAX_DIMENSION, LIGHTNING_SCANOUT_CURSOR_MONOCHROME,
    LIGHTNING_SCANOUT_CURSOR_POSITION_MASK, LIGHTNING_SCANOUT_CURSOR_POSITION_SHIFT,
    LIGHTNING_SCANOUT_IDLE, LIGHTNING_SCANOUT_INVALID, LIGHTNING_SCANOUT_PENDING,
    LIGHTNING_SCANOUT_PIXEL_BYTES, LIGHTNING_SCANOUT_REG_CURSOR_COMMAND,
    LIGHTNING_SCANOUT_REG_CURSOR_FORMAT, LIGHTNING_SCANOUT_REG_CURSOR_HEIGHT,
    LIGHTNING_SCANOUT_REG_CURSOR_HOT_X, LIGHTNING_SCANOUT_REG_CURSOR_HOT_Y,
    LIGHTNING_SCANOUT_REG_CURSOR_PITCH, LIGHTNING_SCANOUT_REG_CURSOR_POSITION,
    LIGHTNING_SCANOUT_REG_CURSOR_STATUS, LIGHTNING_SCANOUT_REG_CURSOR_WIDTH,
    LightningCursorDiagnostics, LightningCursorView, LightningDisplayDiagnostics,
    LightningDisplayRect, LightningDisplayView,
};
use lightning_contracts::scanout;

const CURSOR_MAX_PIXELS: usize =
    (LIGHTNING_SCANOUT_CURSOR_MAX_DIMENSION * LIGHTNING_SCANOUT_CURSOR_MAX_DIMENSION) as usize;

fn next_epoch(value: u32) -> u32 {
    if value == u32::MAX { 1 } else { value + 1 }
}

fn read_le32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn valid_rect(rect: LightningDisplayRect, width: u32, height: u32) -> bool {
    rect.width != 0
        && rect.height != 0
        && rect.x < width
        && rect.y < height
        && rect.width <= width - rect.x
        && rect.height <= height - rect.y
}

fn unite(left: LightningDisplayRect, right: LightningDisplayRect) -> LightningDisplayRect {
    let x = left.x.min(right.x);
    let y = left.y.min(right.y);
    LightningDisplayRect {
        x,
        y,
        width: (left.x + left.width).max(right.x + right.width) - x,
        height: (left.y + left.height).max(right.y + right.height) - y,
    }
}

pub struct LightningDisplayHost {
    pixels: Vec<u8>,
    width: u32,
    height: u32,
    stride: u32,
    offset: u32,
    requested_epoch: u32,
    requested_seq: u32,
    rect_count: u32,
    accepted_epoch: u32,
    accepted_seq: u32,
    completed_epoch: u32,
    completed_seq: u32,
    status: u32,
    result: u32,
    period_ns: u32,
    pending_updates: u32,
    deadline_ns: u64,
    damage: LightningDisplayRect,
    baseline: bool,
    pending: bool,
    blank: bool,
    diagnostics: LightningDisplayDiagnostics,
    publication_bytes: u64,
}

impl Default for LightningDisplayHost {
    fn default() -> Self {
        Self::new()
    }
}

impl LightningDisplayHost {
    pub fn new() -> Self {
        Self {
            pixels: Vec::new(),
            width: 0,
            height: 0,
            stride: 0,
            offset: 0,
            requested_epoch: 0,
            requested_seq: 0,
            rect_count: 0,
            accepted_epoch: 0,
            accepted_seq: 0,
            completed_epoch: 0,
            completed_seq: 0,
            status: LIGHTNING_SCANOUT_IDLE,
            result: LIGHTNING_DISPLAY_OK,
            period_ns: DEFAULT_PERIOD_NS,
            pending_updates: 0,
            deadline_ns: 0,
            damage: LightningDisplayRect::default(),
            baseline: false,
            pending: false,
            blank: false,
            diagnostics: LightningDisplayDiagnostics::default(),
            publication_bytes: 0,
        }
    }

    pub fn reset(&mut self) {
        let diagnostics = self.diagnostics;
        *self = Self::new();
        self.diagnostics = diagnostics;
    }

    fn same_mode(&self, width: u32, height: u32, stride: u32, offset: u32) -> bool {
        self.width == width && self.height == height && self.stride == stride && self.offset == offset
    }

    pub fn reject(&mut self, result: u32) {
        self.result = result;
        if result != LIGHTNING_DISPLAY_OK {
            self.diagnostics.rejected_submissions =
                self.diagnostics.rejected_submissions.saturating_add(1);
        }
    }

    pub fn read(&self, address: u32) -> Option<u32> {
        Some(match address {
            LIGHTNING_DISPLAY_REG_MAGIC => LIGHTNING_DISPLAY_MAGIC,
            LIGHTNING_DISPLAY_REG_VERSION => LIGHTNING_DISPLAY_VERSION,
            LIGHTNING_DISPLAY_REG_CAPABILITIES => LIGHTNING_DISPLAY_CAPABILITIES,
            LIGHTNING_DISPLAY_REG_RECT_COUNT => self.rect_count,
            LIGHTNING_DISPLAY_REG_SUBMITTED_SEQ => self.requested_seq,
            LIGHTNING_DISPLAY_REG_COMPLETED_SEQ => self.completed_seq,
            LIGHTNING_DISPLAY_REG_STATUS => self.status,
            LIGHTNING_DISPLAY_REG_EPOCH => self.requested_epoch,
            LIGHTNING_DISPLAY_REG_COMPLETED_EPOCH => self.completed_epoch,
            LIGHTNING_DISPLAY_REG_RESULT => self.result,
            LIGHTNING_DISPLAY_REG_REFRESH_NS => self.period_ns,
            LIGHTNING_DISPLAY_REG_ACCEPTED_SEQ => self.accepted_seq,
            LIGHTNING_DISPLAY_REG_ACCEPTED_EPOCH => self.accepted_epoch,
            _ => return None,
        })
    }

    pub fn write(&mut self, address: u32, value: u32) -> bool {
        match address {
            LIGHTNING_DISPLAY_REG_RECT_COUNT => self.rect_count = value,
            LIGHTNING_DISPLAY_REG_SUBMITTED_SEQ => self.requested_seq = value,
            LIGHTNING_DISPLAY_REG_EPOCH => self.requested_epoch = value,
            _ => return false,
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub fn submit(
        &mut self,
        command: u32,
        width: u32,
        height: u32,
        stride: u32,
        offset: u32,
        source: Option<&[u8]>,
        descriptors: Option<&[u8]>,
        now_ns: u64,
    ) -> u32 {
        let full = command == LIGHTNING_DISPLAY_FULL;
        let blank = command == LIGHTNING_DISPLAY_DISABLE;
        if !full && !blank && command != LIGHTNING_DISPLAY_DAMAGE {
            self.reject(LIGHTNING_DISPLAY_BAD_COMMAND);
            return LIGHTNING_DISPLAY_BAD_COMMAND;
        }
        if self.pending
            && (blank
                || self.blank
                || self.requested_epoch != self.accepted_epoch
                || !self.same_mode(width, height, stride, offset))
        {
            self.reject(LIGHTNING_DISPLAY_BUSY);
            return LIGHTNING_DISPLAY_BUSY;
        }
        if self.pending_updates == LIGHTNING_DISPLAY_MAX_PENDING_UPDATES {
            self.reject(LIGHTNING_DISPLAY_BUSY);
            return LIGHTNING_DISPLAY_BUSY;
        }

        let new_epoch = self.requested_epoch != self.accepted_epoch;
        let valid_sequence = self.requested_epoch != 0
            && self.requested_seq != 0
            && if self.accepted_epoch == 0 {
                self.requested_seq == 1
            } else if new_epoch {
                !self.pending
                    && full
                    && self.requested_seq == 1
                    && self.requested_epoch == next_epoch(self.accepted_epoch)
            } else {
                self.accepted_seq != u32::MAX && self.requested_seq == self.accepted_seq + 1
            };
        if !valid_sequence {
            self.reject(LIGHTNING_DISPLAY_BAD_SEQUENCE);
            return LIGHTNING_DISPLAY_BAD_SEQUENCE;
        }
        if self.accepted_epoch == 0 && !full {
            self.reject(LIGHTNING_DISPLAY_MODE_REQUIRES_FULL);
            return LIGHTNING_DISPLAY_MODE_REQUIRES_FULL;
        }
        if (full || blank) && self.rect_count != 0 {
            self.reject(LIGHTNING_DISPLAY_BAD_RECT);
            return LIGHTNING_DISPLAY_BAD_RECT;
        }

        let mut rects = [LightningDisplayRect::default(); LIGHTNING_DISPLAY_MAX_RECTS];
        let mut count = self.rect_count as usize;
        let mut snapshot_bytes = 0u64;

        if !blank {
            let Some(src) = source else {
                self.reject(LIGHTNING_DISPLAY_BAD_GEOMETRY);
                return LIGHTNING_DISPLAY_BAD_GEOMETRY;
            };
            if !scanout::valid_geometry(width, height, stride, offset, src.len() as u64) {
                self.reject(LIGHTNING_DISPLAY_BAD_GEOMETRY);
                return LIGHTNING_DISPLAY_BAD_GEOMETRY;
            }
            if !full
                && (!self.baseline
                    || new_epoch
                    || !self.same_mode(width, height, stride, offset))
            {
                self.reject(LIGHTNING_DISPLAY_MODE_REQUIRES_FULL);
                return LIGHTNING_DISPLAY_MODE_REQUIRES_FULL;
            }

            if full {
                rects[0] = LightningDisplayRect {
                    x: 0,
                    y: 0,
                    width,
                    height,
                };
                count = 1;
            } else {
                let Some(desc) = descriptors else {
                    self.reject(LIGHTNING_DISPLAY_BAD_RECT);
                    return LIGHTNING_DISPLAY_BAD_RECT;
                };
                if count == 0
                    || count > LIGHTNING_DISPLAY_MAX_RECTS
                    || desc.len() < count * LIGHTNING_DISPLAY_RECT_BYTES
                {
                    self.reject(LIGHTNING_DISPLAY_BAD_RECT);
                    return LIGHTNING_DISPLAY_BAD_RECT;
                }
                let mut snapshot = [0u8; LIGHTNING_DISPLAY_DAMAGE_BYTES];
                let copy_len = count * LIGHTNING_DISPLAY_RECT_BYTES;
                snapshot[..copy_len].copy_from_slice(&desc[..copy_len]);
                for (index, rect) in rects.iter_mut().enumerate().take(count) {
                    let base = index * LIGHTNING_DISPLAY_RECT_BYTES;
                    *rect = LightningDisplayRect {
                        x: read_le32(&snapshot[base..base + 4]),
                        y: read_le32(&snapshot[base + 4..base + 8]),
                        width: read_le32(&snapshot[base + 8..base + 12]),
                        height: read_le32(&snapshot[base + 12..base + 16]),
                    };
                    if !valid_rect(*rect, width, height) {
                        self.reject(LIGHTNING_DISPLAY_BAD_RECT);
                        return LIGHTNING_DISPLAY_BAD_RECT;
                    }
                }
            }

            let row_bytes = width as usize * LIGHTNING_SCANOUT_PIXEL_BYTES as usize;
            let total_bytes = row_bytes * height as usize;
            let mut replacement = if self.pixels.len() != total_bytes
                || self.width != width
                || self.height != height
            {
                let mut buf = Vec::new();
                if buf.try_reserve_exact(total_bytes).is_err() {
                    self.reject(LIGHTNING_DISPLAY_NO_MEMORY);
                    return LIGHTNING_DISPLAY_NO_MEMORY;
                }
                buf.resize(total_bytes, 0);
                Some(buf)
            } else {
                None
            };

            let destination = replacement.as_deref_mut().unwrap_or(&mut self.pixels);
            let stride_usize = stride as usize;
            let offset_usize = offset as usize;
            for rect in &rects[..count] {
                let x_bytes = rect.x as usize * LIGHTNING_SCANOUT_PIXEL_BYTES as usize;
                let copy_bytes = rect.width as usize * LIGHTNING_SCANOUT_PIXEL_BYTES as usize;
                snapshot_bytes += copy_bytes as u64 * rect.height as u64;
                for row in rect.y..(rect.y + rect.height) {
                    let row_idx = row as usize;
                    let dst_start = row_idx * row_bytes + x_bytes;
                    let src_start = offset_usize + row_idx * stride_usize + x_bytes;
                    destination[dst_start..dst_start + copy_bytes]
                        .copy_from_slice(&src[src_start..src_start + copy_bytes]);
                }
            }

            if let Some(buf) = replacement {
                self.pixels = buf;
            }
            let merged = rects[1..count].iter().copied().fold(rects[0], unite);
            self.damage = if self.pending {
                unite(self.damage, merged)
            } else {
                merged
            };
            self.width = width;
            self.height = height;
            self.stride = stride;
            self.offset = offset;
            self.baseline = true;
        }

        if !self.pending && self.deadline_ns < now_ns {
            self.deadline_ns = now_ns.min(MAXIMUM_CLOCK_NS);
        }
        self.accepted_seq = self.requested_seq;
        self.accepted_epoch = self.requested_epoch;
        self.pending = true;
        self.blank = blank;
        self.pending_updates += 1;
        self.status = LIGHTNING_SCANOUT_PENDING;
        self.publication_bytes = 0;
        self.diagnostics.accepted_submissions =
            self.diagnostics.accepted_submissions.saturating_add(1);
        self.diagnostics.bytes_snapshotted = self
            .diagnostics
            .bytes_snapshotted
            .saturating_add(snapshot_bytes);
        if !full && !blank {
            self.diagnostics.accepted_partial_submissions = self
                .diagnostics
                .accepted_partial_submissions
                .saturating_add(1);
        }
        self.reject(LIGHTNING_DISPLAY_OK);
        LIGHTNING_DISPLAY_OK
    }

    pub fn complete(&mut self, success: bool, now_ns: u64) {
        if !self.pending {
            return;
        }
        self.pending = false;
        self.pending_updates = 0;
        self.status = if success {
            if self.blank {
                LIGHTNING_SCANOUT_IDLE
            } else {
                LIGHTNING_SCANOUT_ACTIVE
            }
        } else {
            LIGHTNING_SCANOUT_INVALID
        };
        self.result = if success {
            LIGHTNING_DISPLAY_OK
        } else {
            LIGHTNING_DISPLAY_PUBLICATION_FAILED
        };
        if success {
            self.completed_epoch = self.accepted_epoch;
            self.completed_seq = self.accepted_seq;
            if !self.blank {
                self.diagnostics.bytes_published = self
                    .diagnostics
                    .bytes_published
                    .saturating_add(self.publication_bytes);
                self.diagnostics.published_frames =
                    self.diagnostics.published_frames.saturating_add(1);
            }
        }
        self.publication_bytes = 0;
        if !success || self.blank {
            self.baseline = false;
        }
        self.deadline_ns = advance_deadline(self.deadline_ns, now_ns, self.period_ns);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn lightning_display_host_new() -> *mut LightningDisplayHost {
    Box::into_raw(Box::new(LightningDisplayHost::new()))
}

/// # Safety
/// `host` must be null or returned by `lightning_display_host_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_display_host_free(host: *mut LightningDisplayHost) {
    if !host.is_null() {
        unsafe { drop(Box::from_raw(host)) };
    }
}

/// # Safety
/// `host` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_display_host_reset(host: *mut LightningDisplayHost) {
    if let Some(host) = unsafe { host.as_mut() } {
        host.reset();
    }
}

/// # Safety
/// `host` and `value` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_display_host_read(
    host: *const LightningDisplayHost,
    address: u32,
    value: *mut u32,
) -> bool {
    let (Some(host), Some(value)) = (unsafe { host.as_ref() }, unsafe { value.as_mut() }) else {
        return false;
    };
    let Some(v) = host.read(address) else {
        return false;
    };
    *value = v;
    true
}

/// # Safety
/// `host` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_display_host_write(
    host: *mut LightningDisplayHost,
    address: u32,
    value: u32,
) -> bool {
    let Some(host) = (unsafe { host.as_mut() }) else {
        return false;
    };
    host.write(address, value)
}

/// # Safety
/// `host` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_display_host_refresh(
    host: *mut LightningDisplayHost,
    millihz: u32,
) {
    if let Some(host) = unsafe { host.as_mut() } {
        host.period_ns = refresh_period(millihz);
    }
}

/// # Safety
/// `host` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_display_host_reject(
    host: *mut LightningDisplayHost,
    result: u32,
) {
    if let Some(host) = unsafe { host.as_mut() } {
        host.reject(result);
    }
}

/// # Safety
/// `host` and `result` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_display_host_diagnostics(
    host: *const LightningDisplayHost,
    result: *mut LightningDisplayDiagnostics,
) -> bool {
    let (Some(host), Some(result)) = (unsafe { host.as_ref() }, unsafe { result.as_mut() }) else {
        return false;
    };
    *result = host.diagnostics;
    result.refresh_period_ns = host.period_ns as u64;
    true
}

/// # Safety
/// `host` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_display_host_cursor_published(
    host: *mut LightningDisplayHost,
    shape: bool,
    moved: bool,
) {
    if let Some(host) = unsafe { host.as_mut() } {
        if shape {
            host.diagnostics.cursor_publications =
                host.diagnostics.cursor_publications.saturating_add(1);
        }
        if moved {
            host.diagnostics.cursor_move_publications =
                host.diagnostics.cursor_move_publications.saturating_add(1);
        }
    }
}

/// # Safety
/// `source` and `descriptors`, when non-null, must be readable for `source_bytes` and
/// `descriptor_bytes` respectively and must not overlap host-owned state.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_display_host_submit(
    host: *mut LightningDisplayHost,
    command: u32,
    width: u32,
    height: u32,
    stride: u32,
    offset: u32,
    source: *const u8,
    source_bytes: usize,
    descriptors: *const u8,
    descriptor_bytes: usize,
    now_ns: u64,
) -> u32 {
    let Some(host) = (unsafe { host.as_mut() }) else {
        return LIGHTNING_DISPLAY_NO_MEMORY;
    };
    let src = if source.is_null() {
        None
    } else {
        Some(unsafe { core::slice::from_raw_parts(source, source_bytes) })
    };
    let desc = if descriptors.is_null() {
        None
    } else {
        Some(unsafe { core::slice::from_raw_parts(descriptors, descriptor_bytes) })
    };
    host.submit(command, width, height, stride, offset, src, desc, now_ns)
}

/// # Safety
/// `host` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_display_host_pending(
    host: *const LightningDisplayHost,
) -> bool {
    unsafe { host.as_ref() }.is_some_and(|h| h.pending)
}

/// # Safety
/// `host` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_display_host_deadline(
    host: *const LightningDisplayHost,
) -> u64 {
    unsafe { host.as_ref() }.map_or(0, |h| h.deadline_ns)
}

/// # Safety
/// `host` and `view` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_display_host_view(
    host: *const LightningDisplayHost,
    view: *mut LightningDisplayView,
) -> bool {
    let (Some(host), Some(view)) = (unsafe { host.as_ref() }, unsafe { view.as_mut() }) else {
        return false;
    };
    if !host.pending {
        return false;
    }
    *view = LightningDisplayView {
        pixels: if host.pixels.is_empty() {
            core::ptr::null()
        } else {
            host.pixels.as_ptr()
        },
        width: host.width,
        height: host.height,
        damage: host.damage,
        blank: host.blank,
    };
    true
}

/// # Safety
/// `destination` must be writable for `destination_bytes` bytes and non-overlapping with staging.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_display_host_copy(
    host: *mut LightningDisplayHost,
    destination: *mut u8,
    destination_bytes: usize,
    width: u32,
    height: u32,
    stride: usize,
    full: bool,
    copied: *mut LightningDisplayRect,
) -> bool {
    let (Some(host), Some(copied)) = (unsafe { host.as_mut() }, unsafe { copied.as_mut() }) else {
        return false;
    };
    if destination.is_null()
        || !host.pending
        || host.blank
        || host.pixels.is_empty()
        || width != host.width
        || height != host.height
        || stride > u32::MAX as usize
        || !scanout::valid_geometry(width, height, stride as u32, 0, destination_bytes as u64)
    {
        return false;
    }

    let source_stride = width as usize * LIGHTNING_SCANOUT_PIXEL_BYTES as usize;
    let source_bytes = source_stride * height as usize;
    let dst_addr = destination as usize;
    let src_addr = host.pixels.as_ptr() as usize;
    let overlaps = if dst_addr >= src_addr {
        dst_addr - src_addr < source_bytes
    } else {
        src_addr - dst_addr < destination_bytes
    };
    if overlaps {
        return false;
    }

    let damage = if full {
        LightningDisplayRect {
            x: 0,
            y: 0,
            width,
            height,
        }
    } else {
        host.damage
    };
    let x_bytes = damage.x as usize * LIGHTNING_SCANOUT_PIXEL_BYTES as usize;
    let copy_bytes = damage.width as usize * LIGHTNING_SCANOUT_PIXEL_BYTES as usize;
    let dst = unsafe { core::slice::from_raw_parts_mut(destination, destination_bytes) };
    for row in damage.y..(damage.y + damage.height) {
        let row_idx = row as usize;
        let dst_start = row_idx * stride + x_bytes;
        let src_start = row_idx * source_stride + x_bytes;
        dst[dst_start..dst_start + copy_bytes]
            .copy_from_slice(&host.pixels[src_start..src_start + copy_bytes]);
    }
    *copied = damage;
    host.publication_bytes = copy_bytes as u64 * damage.height as u64;
    true
}

/// # Safety
/// `host` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_display_host_complete(
    host: *mut LightningDisplayHost,
    success: bool,
    now_ns: u64,
) {
    if let Some(host) = unsafe { host.as_mut() } {
        host.complete(success, now_ns);
    }
}

pub fn cursor_exact_slice(
    format: u32,
    width: u32,
    height: u32,
    pitch: u32,
    hot_x: u32,
    hot_y: u32,
    shape: &[u8],
    pixels: &mut [u32],
) -> bool {
    let kind = match format {
        LIGHTNING_SCANOUT_CURSOR_MONOCHROME => CursorFormat::Monochrome,
        LIGHTNING_SCANOUT_CURSOR_COLOR => CursorFormat::Color,
        LIGHTNING_SCANOUT_CURSOR_MASKED_COLOR => CursorFormat::MaskedColor,
        _ => return false,
    };
    let layout = CursorLayout {
        width,
        height,
        pitch,
        hot_x,
        hot_y,
        format: kind,
    };
    if !exact_shape(layout, LIGHTNING_SCANOUT_CURSOR_MAX_DIMENSION, shape) {
        return false;
    }
    scanout::convert_cursor(format, width, height, pitch, hot_x, hot_y, shape, pixels)
}

/// # Safety
/// `shape` must be readable for `shape_bytes` and `pixels` writable for `pixel_count` u32s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_display_cursor_exact(
    format: u32,
    width: u32,
    height: u32,
    pitch: u32,
    hot_x: u32,
    hot_y: u32,
    shape: *const u8,
    shape_bytes: usize,
    pixels: *mut u32,
    pixel_count: usize,
) -> bool {
    if shape.is_null() || pixels.is_null() {
        return false;
    }
    let shape = unsafe { core::slice::from_raw_parts(shape, shape_bytes) };
    let pixels = unsafe { core::slice::from_raw_parts_mut(pixels, pixel_count) };
    cursor_exact_slice(format, width, height, pitch, hot_x, hot_y, shape, pixels)
}

pub fn decode_cursor_position(packed: u32, hot_x: u32, hot_y: u32) -> Option<(i32, i32)> {
    if hot_x >= LIGHTNING_SCANOUT_CURSOR_MAX_DIMENSION
        || hot_y >= LIGHTNING_SCANOUT_CURSOR_MAX_DIMENSION
    {
        return None;
    }
    let raw_x = (packed & LIGHTNING_SCANOUT_CURSOR_POSITION_MASK) as u16 as i16 as i32;
    let raw_y = (packed >> LIGHTNING_SCANOUT_CURSOR_POSITION_SHIFT) as u16 as i16 as i32;
    Some((raw_x + hot_x as i32, raw_y + hot_y as i32))
}

/// # Safety
/// `x` and `y` must be null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_display_cursor_position(
    packed: u32,
    hot_x: u32,
    hot_y: u32,
    x: *mut i32,
    y: *mut i32,
) -> bool {
    let Some((px, py)) = decode_cursor_position(packed, hot_x, hot_y) else {
        return false;
    };
    if let Some(x) = unsafe { x.as_mut() } {
        *x = px;
    }
    if let Some(y) = unsafe { y.as_mut() } {
        *y = py;
    }
    true
}

// ── Independent cursor plane host ───────────────────────────────────────────

pub struct LightningCursorHost {
    pixels: [u32; CURSOR_MAX_PIXELS],
    width: u32,
    height: u32,
    pitch: u32,
    hot_x: u32,
    hot_y: u32,
    format: u32,
    accepted_width: u32,
    accepted_height: u32,
    accepted_hot_x: u32,
    accepted_hot_y: u32,
    status: u32,
    position: u32,
    published_position: u32,
    serial: u64,
    published_serial: u64,
    shape_serial: u64,
    published_shape_serial: u64,
    valid: bool,
    canvas: bool,
    requested_visible: bool,
    published_visible: bool,
    needs_hide: bool,
    replay: bool,
    faults: u32,
    diagnostics: LightningCursorDiagnostics,
}

impl Default for LightningCursorHost {
    fn default() -> Self {
        Self::new()
    }
}

impl LightningCursorHost {
    pub fn new() -> Self {
        Self {
            pixels: [0; CURSOR_MAX_PIXELS],
            width: 0,
            height: 0,
            pitch: 0,
            hot_x: 0,
            hot_y: 0,
            format: 0,
            accepted_width: 0,
            accepted_height: 0,
            accepted_hot_x: 0,
            accepted_hot_y: 0,
            status: LIGHTNING_SCANOUT_IDLE,
            position: 0,
            published_position: 0,
            serial: 1,
            published_serial: 0,
            shape_serial: 0,
            published_shape_serial: 0,
            valid: false,
            canvas: false,
            requested_visible: false,
            published_visible: false,
            needs_hide: true,
            replay: false,
            faults: 0,
            diagnostics: LightningCursorDiagnostics::default(),
        }
    }

    fn changed(&mut self) {
        if self.serial == u64::MAX {
            self.valid = false;
            self.requested_visible = false;
            self.status = LIGHTNING_SCANOUT_INVALID;
            return;
        }
        self.serial += 1;
    }

    fn reject(&mut self) {
        self.valid = false;
        self.requested_visible = false;
        self.status = LIGHTNING_SCANOUT_INVALID;
        self.needs_hide = true;
        self.diagnostics.rejects = self.diagnostics.rejects.saturating_add(1);
        self.changed();
    }

    pub fn reset(&mut self) {
        self.width = 0;
        self.height = 0;
        self.pitch = 0;
        self.hot_x = 0;
        self.hot_y = 0;
        self.format = 0;
        self.position = 0;
        self.valid = false;
        self.canvas = false;
        self.requested_visible = false;
        self.status = LIGHTNING_SCANOUT_IDLE;
        self.needs_hide = true;
        self.faults = 0;
        self.changed();
    }

    pub fn read(&self, address: u32) -> Option<u32> {
        Some(match address {
            LIGHTNING_SCANOUT_REG_CURSOR_WIDTH => self.width,
            LIGHTNING_SCANOUT_REG_CURSOR_HEIGHT => self.height,
            LIGHTNING_SCANOUT_REG_CURSOR_PITCH => self.pitch,
            LIGHTNING_SCANOUT_REG_CURSOR_HOT_X => self.hot_x,
            LIGHTNING_SCANOUT_REG_CURSOR_HOT_Y => self.hot_y,
            LIGHTNING_SCANOUT_REG_CURSOR_FORMAT => self.format,
            LIGHTNING_SCANOUT_REG_CURSOR_STATUS => self.status,
            LIGHTNING_SCANOUT_REG_CURSOR_POSITION => self.position,
            LIGHTNING_SCANOUT_REG_CURSOR_COMMAND => {
                if self.published_visible {
                    LIGHTNING_SCANOUT_CURSOR_DEFINE
                } else {
                    LIGHTNING_SCANOUT_CURSOR_HIDE
                }
            }
            _ => return None,
        })
    }

    pub fn write(&mut self, address: u32, value: u32, shape: Option<&[u8]>) -> bool {
        match address {
            LIGHTNING_SCANOUT_REG_CURSOR_WIDTH => {
                self.width = value;
                return true;
            }
            LIGHTNING_SCANOUT_REG_CURSOR_HEIGHT => {
                self.height = value;
                return true;
            }
            LIGHTNING_SCANOUT_REG_CURSOR_PITCH => {
                self.pitch = value;
                return true;
            }
            LIGHTNING_SCANOUT_REG_CURSOR_HOT_X => {
                self.hot_x = value;
                return true;
            }
            LIGHTNING_SCANOUT_REG_CURSOR_HOT_Y => {
                self.hot_y = value;
                return true;
            }
            LIGHTNING_SCANOUT_REG_CURSOR_FORMAT => {
                self.format = value;
                return true;
            }
            LIGHTNING_SCANOUT_REG_CURSOR_POSITION => {
                self.position = value;
                self.requested_visible = self.valid && self.canvas;
                self.diagnostics.moves = self.diagnostics.moves.saturating_add(1);
                self.changed();
                return true;
            }
            LIGHTNING_SCANOUT_REG_CURSOR_COMMAND => {
                if value == LIGHTNING_SCANOUT_CURSOR_HIDE {
                    self.requested_visible = false;
                    self.needs_hide = true;
                    self.changed();
                    return true;
                }
                if value != LIGHTNING_SCANOUT_CURSOR_DEFINE {
                    self.reject();
                    return true;
                }
            }
            _ => return false,
        }

        let mut converted = [0u32; CURSOR_MAX_PIXELS];
        let count = self.width as u64 * self.height as u64;
        let ok = count <= CURSOR_MAX_PIXELS as u64
            && shape.is_some_and(|bytes| {
                cursor_exact_slice(
                    self.format,
                    self.width,
                    self.height,
                    self.pitch,
                    self.hot_x,
                    self.hot_y,
                    bytes,
                    &mut converted[..count as usize],
                )
            });
        if !ok {
            self.reject();
            return true;
        }

        self.pixels = converted;
        self.accepted_width = self.width;
        self.accepted_height = self.height;
        self.accepted_hot_x = self.hot_x;
        self.accepted_hot_y = self.hot_y;
        self.valid = true;
        self.status = LIGHTNING_SCANOUT_ACTIVE;
        self.diagnostics.defines = self.diagnostics.defines.saturating_add(1);
        self.changed();
        self.shape_serial = self.serial;
        true
    }

    pub fn view(&self) -> Option<LightningCursorView> {
        if self.serial == self.published_serial {
            return None;
        }
        let visible = self.valid && self.canvas && self.requested_visible;
        let visibility_changed = visible != self.published_visible;
        let shape_changed = self.needs_hide
            || (visible && self.replay)
            || visibility_changed
            || (visible && self.shape_serial != self.published_shape_serial);
        let (x, y) = decode_cursor_position(
            self.position,
            self.accepted_hot_x,
            self.accepted_hot_y,
        )
        .unwrap_or((0, 0));
        let mouse_changed = self.needs_hide
            || visibility_changed
            || (visible && (shape_changed || self.position != self.published_position));
        Some(LightningCursorView {
            serial: self.serial,
            width: self.accepted_width,
            height: self.accepted_height,
            hot_x: self.accepted_hot_x,
            hot_y: self.accepted_hot_y,
            mouse_x: x,
            mouse_y: y,
            visible,
            shape_changed,
            mouse_changed,
        })
    }

    pub fn complete(&mut self, serial: u64) -> bool {
        let Some(view) = self.view() else {
            return false;
        };
        if view.serial != serial {
            return false;
        }
        self.published_serial = serial;
        self.published_visible = view.visible;
        self.published_position = self.position;
        self.published_shape_serial = self.shape_serial;
        self.needs_hide = false;
        self.replay = false;
        self.diagnostics.shown = view.visible;
        if view.visible && view.mouse_changed {
            self.diagnostics.mouse_x = view.mouse_x;
            self.diagnostics.mouse_y = view.mouse_y;
        }
        true
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn lightning_cursor_host_new() -> *mut LightningCursorHost {
    Box::into_raw(Box::new(LightningCursorHost::new()))
}

/// # Safety
/// `host` must be null or returned by `lightning_cursor_host_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_host_free(host: *mut LightningCursorHost) {
    if !host.is_null() {
        unsafe { drop(Box::from_raw(host)) };
    }
}

/// # Safety
/// `host` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_host_reset(host: *mut LightningCursorHost) {
    if let Some(host) = unsafe { host.as_mut() } {
        host.reset();
    }
}

/// # Safety
/// `host` and `value` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_host_read(
    host: *const LightningCursorHost,
    address: u32,
    value: *mut u32,
) -> bool {
    let (Some(host), Some(value)) = (unsafe { host.as_ref() }, unsafe { value.as_mut() }) else {
        return false;
    };
    let Some(v) = host.read(address) else {
        return false;
    };
    *value = v;
    true
}

/// # Safety
/// `shape`, when non-null, must be readable for `shape_bytes` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_host_write(
    host: *mut LightningCursorHost,
    address: u32,
    value: u32,
    shape: *const u8,
    shape_bytes: usize,
) -> bool {
    let Some(host) = (unsafe { host.as_mut() }) else {
        return false;
    };
    let slice = if shape.is_null() {
        None
    } else {
        Some(unsafe { core::slice::from_raw_parts(shape, shape_bytes) })
    };
    host.write(address, value, slice)
}

/// # Safety
/// `host` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_host_canvas(
    host: *mut LightningCursorHost,
    enabled: bool,
) {
    if let Some(host) = unsafe { host.as_mut() } {
        if host.canvas == enabled {
            return;
        }
        host.canvas = enabled;
        if !enabled {
            host.requested_visible = false;
            host.needs_hide = true;
        }
        host.changed();
    }
}

/// # Safety
/// `host` and `view` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_host_view(
    host: *const LightningCursorHost,
    view: *mut LightningCursorView,
) -> bool {
    let (Some(host), Some(view)) = (unsafe { host.as_ref() }, unsafe { view.as_mut() }) else {
        return false;
    };
    let Some(v) = host.view() else {
        return false;
    };
    *view = v;
    true
}

/// # Safety
/// `pixels` must be writable for `count` u32s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_host_copy(
    host: *const LightningCursorHost,
    serial: u64,
    pixels: *mut u32,
    count: usize,
) -> bool {
    let Some(host) = (unsafe { host.as_ref() }) else {
        return false;
    };
    if pixels.is_null()
        || !host.valid
        || serial != host.serial
        || count != host.accepted_width as usize * host.accepted_height as usize
    {
        return false;
    }
    let out = unsafe { core::slice::from_raw_parts_mut(pixels, count) };
    out.copy_from_slice(&host.pixels[..count]);
    true
}

/// # Safety
/// `host` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_host_complete(
    host: *mut LightningCursorHost,
    serial: u64,
) -> bool {
    let Some(host) = (unsafe { host.as_mut() }) else {
        return false;
    };
    host.complete(serial)
}

/// # Safety
/// `host` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_host_ui_rejected(host: *mut LightningCursorHost) {
    if let Some(host) = unsafe { host.as_mut() } {
        host.reject();
    }
}

/// # Safety
/// `host` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_host_retry(host: *mut LightningCursorHost) {
    if let Some(host) = unsafe { host.as_mut() } {
        host.replay = true;
        host.changed();
    }
}

/// # Safety
/// `host` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_host_detached(host: *mut LightningCursorHost) {
    if let Some(host) = unsafe { host.as_mut() } {
        host.published_visible = false;
        host.diagnostics.shown = false;
        host.replay = true;
        host.changed();
    }
}

/// # Safety
/// `host` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_host_set_faults(
    host: *mut LightningCursorHost,
    count: u32,
) -> bool {
    let Some(host) = (unsafe { host.as_mut() }) else {
        return false;
    };
    if count > 2 {
        return false;
    }
    host.faults = count;
    true
}

/// # Safety
/// `host` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_host_faults(host: *const LightningCursorHost) -> u32 {
    unsafe { host.as_ref() }.map_or(0, |h| h.faults)
}

/// # Safety
/// `host` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_host_fault(
    host: *mut LightningCursorHost,
    serial: u64,
) -> bool {
    let Some(host) = (unsafe { host.as_mut() }) else {
        return false;
    };
    let Some(view) = host.view() else {
        return false;
    };
    if view.serial != serial || !view.visible || host.faults == 0 {
        return false;
    }
    host.faults -= 1;
    host.reject();
    true
}

/// # Safety
/// `host` and `result` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_host_diagnostics(
    host: *const LightningCursorHost,
    result: *mut LightningCursorDiagnostics,
) -> bool {
    let (Some(host), Some(result)) = (unsafe { host.as_ref() }, unsafe { result.as_mut() }) else {
        return false;
    };
    *result = host.diagnostics;
    true
}

/// # Safety
/// `window_x` and `window_y` must be non-null writable pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_viewport(
    x: i32,
    y: i32,
    canvas_width: u32,
    canvas_height: u32,
    widget_width: u32,
    widget_height: u32,
    scale_x: f64,
    scale_y: f64,
    window_x: *mut i32,
    window_y: *mut i32,
) -> bool {
    let (Some(wx), Some(wy)) = (unsafe { window_x.as_mut() }, unsafe { window_y.as_mut() }) else {
        return false;
    };
    let (Some(tx), Some(ty)) = (
        viewport_axis(x, canvas_width, widget_width, scale_x),
        viewport_axis(y, canvas_height, widget_height, scale_y),
    ) else {
        return false;
    };
    *wx = tx;
    *wy = ty;
    true
}

/// # Safety
/// `x` and `y` must be non-null writable pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_canvas_point(
    window_x: f64,
    window_y: f64,
    canvas_width: u32,
    canvas_height: u32,
    widget_width: u32,
    widget_height: u32,
    scale_x: f64,
    scale_y: f64,
    x: *mut i32,
    y: *mut i32,
) -> bool {
    let (Some(ox), Some(oy)) = (unsafe { x.as_mut() }, unsafe { y.as_mut() }) else {
        return false;
    };
    let (Some(tx), Some(ty)) = (
        canvas_axis(window_x, canvas_width, widget_width, scale_x),
        canvas_axis(window_y, canvas_height, widget_height, scale_y),
    ) else {
        return false;
    };
    *ox = tx;
    *oy = ty;
    true
}

/// # Safety
/// `pixels` must be readable for `count` u32s and `rgba` writable for `bytes` u8s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_rgba(
    pixels: *const u32,
    count: usize,
    rgba: *mut u8,
    bytes: usize,
) -> bool {
    if pixels.is_null() || rgba.is_null() || count > bytes / 4 {
        return false;
    }
    let src = unsafe { core::slice::from_raw_parts(pixels, count) };
    let dst = unsafe { core::slice::from_raw_parts_mut(rgba, count * 4) };
    for (i, &pixel) in src.iter().enumerate() {
        dst[i * 4] = (pixel >> 16) as u8;
        dst[i * 4 + 1] = (pixel >> 8) as u8;
        dst[i * 4 + 2] = pixel as u8;
        dst[i * 4 + 3] = (pixel >> 24) as u8;
    }
    true
}

/// # Safety
/// Output pointers must be non-null writable pointers.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn lightning_cursor_scaled_shape(
    width: u32,
    height: u32,
    hot_x: u32,
    hot_y: u32,
    scale_x: f64,
    scale_y: f64,
    maximum_width: u32,
    maximum_height: u32,
    scaled_width: *mut u32,
    scaled_height: *mut u32,
    scaled_hot_x: *mut u32,
    scaled_hot_y: *mut u32,
) -> bool {
    let (Some(sw), Some(sh), Some(shx), Some(shy)) = (
        unsafe { scaled_width.as_mut() },
        unsafe { scaled_height.as_mut() },
        unsafe { scaled_hot_x.as_mut() },
        unsafe { scaled_hot_y.as_mut() },
    ) else {
        return false;
    };
    if width == 0
        || height == 0
        || hot_x >= width
        || hot_y >= height
        || !(scale_x > 0.0)
        || !(scale_y > 0.0)
        || scale_x > 1024.0
        || scale_y > 1024.0
    {
        return false;
    }
    let target_width = width as f64 * scale_x;
    let target_height = height as f64 * scale_y;
    if !(target_width <= maximum_width as f64 && target_height <= maximum_height as f64)
        || target_width > i32::MAX as f64
        || target_height > i32::MAX as f64
    {
        return false;
    }
    let integer_width = 1u32.max(target_width as u32);
    let integer_height = 1u32.max(target_height as u32);
    *sw = integer_width;
    *sh = integer_height;
    *shx = (integer_width - 1).min((hot_x as f64 * scale_x) as u32);
    *shy = (integer_height - 1).min((hot_y as f64 * scale_y) as u32);
    true
}
