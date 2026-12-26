//! Module: lightning.display.types
//! Purpose: Exact `#[repr(C)]` ABI types and constants shared with QEMU C headers.
//! Created: 2026-12-25
//! Architecture: Reuses `lightning_contracts::scanout` and `lightning_contracts::memory`
//! as the single source of truth; compile-time assertions verify exact C struct layouts.

use core::ffi::{c_char, c_void};
use core::mem::{offset_of, size_of};

pub use lightning_contracts::memory::ARENA_BYTES as LIGHTNING_MEMORY_ARENA_BYTES;
pub use lightning_contracts::scanout::{
    ACTIVE as LIGHTNING_SCANOUT_ACTIVE,
    CURSOR_COLOR as LIGHTNING_SCANOUT_CURSOR_COLOR,
    CURSOR_DEFINE as LIGHTNING_SCANOUT_CURSOR_DEFINE,
    CURSOR_HIDE as LIGHTNING_SCANOUT_CURSOR_HIDE,
    CURSOR_MASKED_COLOR as LIGHTNING_SCANOUT_CURSOR_MASKED_COLOR,
    CURSOR_MAX_DIMENSION as LIGHTNING_SCANOUT_CURSOR_MAX_DIMENSION,
    CURSOR_MONOCHROME as LIGHTNING_SCANOUT_CURSOR_MONOCHROME,
    CURSOR_POSITION_MASK as LIGHTNING_SCANOUT_CURSOR_POSITION_MASK,
    CURSOR_POSITION_SHIFT as LIGHTNING_SCANOUT_CURSOR_POSITION_SHIFT,
    IDLE as LIGHTNING_SCANOUT_IDLE,
    INVALID as LIGHTNING_SCANOUT_INVALID,
    MAX_DIMENSION as LIGHTNING_GDI_MAX_DIMENSION,
    MODE_REFRESH_HZ as LIGHTNING_SCANOUT_MODE_REFRESH_HZ,
    PENDING as LIGHTNING_SCANOUT_PENDING,
    PIXEL_BYTES as LIGHTNING_SCANOUT_PIXEL_BYTES,
    REG_CURSOR_COMMAND as LIGHTNING_SCANOUT_REG_CURSOR_COMMAND,
    REG_CURSOR_FORMAT as LIGHTNING_SCANOUT_REG_CURSOR_FORMAT,
    REG_CURSOR_HEIGHT as LIGHTNING_SCANOUT_REG_CURSOR_HEIGHT,
    REG_CURSOR_HOT_X as LIGHTNING_SCANOUT_REG_CURSOR_HOT_X,
    REG_CURSOR_HOT_Y as LIGHTNING_SCANOUT_REG_CURSOR_HOT_Y,
    REG_CURSOR_PITCH as LIGHTNING_SCANOUT_REG_CURSOR_PITCH,
    REG_CURSOR_POSITION as LIGHTNING_SCANOUT_REG_CURSOR_POSITION,
    REG_CURSOR_STATUS as LIGHTNING_SCANOUT_REG_CURSOR_STATUS,
    REG_CURSOR_WIDTH as LIGHTNING_SCANOUT_REG_CURSOR_WIDTH,
};

// ── lightning-display.h ─────────────────────────────────────────────────────

pub const LIGHTNING_DISPLAY_MAGIC: u32 = 0x3250_4451;
pub const LIGHTNING_DISPLAY_VERSION: u32 = 1;
pub const LIGHTNING_DISPLAY_REG_MAGIC: u32 = 0x360;
pub const LIGHTNING_DISPLAY_REG_VERSION: u32 = 0x364;
pub const LIGHTNING_DISPLAY_REG_CAPABILITIES: u32 = 0x368;
pub const LIGHTNING_DISPLAY_REG_RECT_COUNT: u32 = 0x36c;
pub const LIGHTNING_DISPLAY_REG_SUBMITTED_SEQ: u32 = 0x370;
pub const LIGHTNING_DISPLAY_REG_COMPLETED_SEQ: u32 = 0x374;
pub const LIGHTNING_DISPLAY_REG_STATUS: u32 = 0x378;
pub const LIGHTNING_DISPLAY_REG_COMMAND: u32 = 0x37c;
pub const LIGHTNING_DISPLAY_REG_EPOCH: u32 = 0x380;
pub const LIGHTNING_DISPLAY_REG_COMPLETED_EPOCH: u32 = 0x384;
pub const LIGHTNING_DISPLAY_REG_RESULT: u32 = 0x388;
pub const LIGHTNING_DISPLAY_REG_REFRESH_NS: u32 = 0x38c;
pub const LIGHTNING_DISPLAY_REG_ACCEPTED_SEQ: u32 = 0x390;
pub const LIGHTNING_DISPLAY_REG_ACCEPTED_EPOCH: u32 = 0x394;
pub const LIGHTNING_DISPLAY_END: u32 = 0x398;

pub const LIGHTNING_DISPLAY_DAMAGE_OFFSET: u32 = 0x800;
pub const LIGHTNING_DISPLAY_MAX_RECTS: usize = 64;
pub const LIGHTNING_DISPLAY_RECT_BYTES: usize = 16;
pub const LIGHTNING_DISPLAY_DAMAGE_BYTES: usize =
    LIGHTNING_DISPLAY_MAX_RECTS * LIGHTNING_DISPLAY_RECT_BYTES;
pub const LIGHTNING_DISPLAY_MAX_PENDING_UPDATES: u32 = 1024;
pub const LIGHTNING_DISPLAY_NANOSECONDS_PER_SECOND: u32 = 1_000_000_000;

pub const LIGHTNING_DISPLAY_COPY_ON_SUBMIT: u32 = 1;
pub const LIGHTNING_DISPLAY_PARTIAL_DAMAGE: u32 = 2;
pub const LIGHTNING_DISPLAY_PACED_UI_COMPLETION: u32 = 4;
pub const LIGHTNING_DISPLAY_COALESCED_UPDATES: u32 = 8;
pub const LIGHTNING_DISPLAY_CAPABILITIES: u32 = LIGHTNING_DISPLAY_COPY_ON_SUBMIT
    | LIGHTNING_DISPLAY_PARTIAL_DAMAGE
    | LIGHTNING_DISPLAY_PACED_UI_COMPLETION
    | LIGHTNING_DISPLAY_COALESCED_UPDATES;

pub const LIGHTNING_DISPLAY_DISABLE: u32 = 0;
pub const LIGHTNING_DISPLAY_FULL: u32 = 1;
pub const LIGHTNING_DISPLAY_DAMAGE: u32 = 2;

pub const LIGHTNING_DISPLAY_OK: u32 = 0;
pub const LIGHTNING_DISPLAY_BUSY: u32 = 1;
pub const LIGHTNING_DISPLAY_BAD_RECT: u32 = 2;
pub const LIGHTNING_DISPLAY_BAD_SEQUENCE: u32 = 3;
pub const LIGHTNING_DISPLAY_MODE_REQUIRES_FULL: u32 = 4;
pub const LIGHTNING_DISPLAY_NO_MEMORY: u32 = 5;
pub const LIGHTNING_DISPLAY_BAD_GEOMETRY: u32 = 6;
pub const LIGHTNING_DISPLAY_BAD_COMMAND: u32 = 7;
pub const LIGHTNING_DISPLAY_PUBLICATION_FAILED: u32 = 8;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LightningDisplayRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LightningDisplayView {
    pub pixels: *const u8,
    pub width: u32,
    pub height: u32,
    pub damage: LightningDisplayRect,
    pub blank: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LightningDisplayDiagnostics {
    pub accepted_submissions: u64,
    pub accepted_partial_submissions: u64,
    pub rejected_submissions: u64,
    pub bytes_snapshotted: u64,
    pub bytes_published: u64,
    pub published_frames: u64,
    pub refresh_period_ns: u64,
    pub cursor_publications: u64,
    pub cursor_move_publications: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LightningCursorView {
    pub serial: u64,
    pub width: u32,
    pub height: u32,
    pub hot_x: u32,
    pub hot_y: u32,
    pub mouse_x: i32,
    pub mouse_y: i32,
    pub visible: bool,
    pub shape_changed: bool,
    pub mouse_changed: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LightningCursorDiagnostics {
    pub defines: u64,
    pub rejects: u64,
    pub moves: u64,
    pub mouse_x: i32,
    pub mouse_y: i32,
    pub shown: bool,
}

// ── ui/lightning-presentation.h ─────────────────────────────────────────────

pub const LIGHTNING_PRESENTATION_CONSUMERS: usize = 16;
pub const LIGHTNING_PRESENTATION_HISTORY: usize = 64;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LightningPresentationStatus {
    pub offered_serial: u64,
    pub accepted_serial: u64,
    pub consumed_serial: u64,
    pub rejected_serial: u64,
    pub cancelled_serial: u64,
    pub superseded_frames: u64,
    pub active_consumers: u32,
    pub pending_frames: u32,
}

// ── lightning-gtk-damage.h ──────────────────────────────────────────────────

pub const LIGHTNING_GTK_DAMAGE_MAX_RECTS: usize = 8;
pub const LIGHTNING_GTK_DAMAGE_MAX_BUFFER_AGE: u32 = 4;
pub const LIGHTNING_GTK_DAMAGE_UNKNOWN_BUFFER_AGE: u32 = 0;
pub const LIGHTNING_GTK_DAMAGE_RETAINED_BUFFER_AGE: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LightningGtkDamageLayout {
    pub source_width: u32,
    pub source_height: u32,
    pub widget_width: u32,
    pub widget_height: u32,
    pub device_scale: u32,
    pub dest_x: u32,
    pub dest_y: u32,
    pub dest_width: u32,
    pub dest_height: u32,
    pub source_y_0_top: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LightningGtkDamageRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LightningGtkDamageRegion {
    pub count: u32,
    pub full: bool,
    pub rects: [LightningGtkDamageRect; LIGHTNING_GTK_DAMAGE_MAX_RECTS],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LightningGtkDamagePlan {
    pub draw: bool,
    pub repaint: LightningGtkDamageRegion,
    pub swap: LightningGtkDamageRegion,
    pub late_queue: LightningGtkDamageRegion,
    pub queued_pixels: u64,
    pub repaint_pixels: u64,
    pub swap_pixels: u64,
    pub framebuffer_pixels: u64,
    pub buffer_age: u32,
}

// ── lightning-gdi.h ─────────────────────────────────────────────────────────

pub const LIGHTNING_GDI_MAGIC: u32 = 0x3144_474c;
pub const LIGHTNING_GDI_VERSION: u32 = 1;
pub const LIGHTNING_GDI_PIXEL_BYTES: u32 = LIGHTNING_SCANOUT_PIXEL_BYTES;
pub const LIGHTNING_GDI_MAX_RECTS: usize = LIGHTNING_DISPLAY_MAX_RECTS;
pub const LIGHTNING_GDI_MAX_PENDING_FENCES: usize = 64;
pub const LIGHTNING_GDI_MAX_PENDING_PIXEL_BYTES: u32 = 67_108_864;
pub const LIGHTNING_GDI_TRANSFER_OFFSET: usize = 67_108_864;
pub const LIGHTNING_GDI_TRANSFER_BYTES: usize = 16_777_216;
pub const LIGHTNING_GDI_PIXEL_OFFSET: usize = 4096;
pub const LIGHTNING_GDI_MAX_PIXEL_BYTES: u32 =
    (LIGHTNING_GDI_TRANSFER_BYTES - LIGHTNING_GDI_PIXEL_OFFSET) as u32;

pub const LIGHTNING_GDI_SOURCE_ALPHA: u32 = 1;
pub const LIGHTNING_GDI_SOURCE_32BPP: u32 = 2;
pub const LIGHTNING_GDI_UPLOAD_BEGIN: u32 = 4;
pub const LIGHTNING_GDI_UPLOAD_END: u32 = 8;
pub const LIGHTNING_GDI_ROP_SOURCE_NONE: u32 = 0;
pub const LIGHTNING_GDI_ROP_SOURCE_SCREEN: u32 = 16;
pub const LIGHTNING_GDI_ROP_SOURCE_UPLOAD: u32 = 32;

pub const LIGHTNING_GDI_COMMAND_BYTES: usize = 96;
pub const LIGHTNING_GDI_RASTER_BYTES: usize = 144;
pub const LIGHTNING_GDI_GRADIENT_BYTES: usize = 88;
pub const LIGHTNING_GDI_EXTERNAL_IMAGE_BYTES: usize = 48;
pub const LIGHTNING_GDI_EXTERNAL_IMAGE_VERSION: u32 = 1;
pub const LIGHTNING_GDI_EXTERNAL_REPLACEABLE: u32 = 1;
pub const LIGHTNING_GDI_GRADIENT_VERSION: u32 = 1;
pub const LIGHTNING_GDI_GRADIENT_RECT_H: u32 = 0;
pub const LIGHTNING_GDI_GRADIENT_RECT_V: u32 = 1;
pub const LIGHTNING_GDI_GRADIENT_TRIANGLE: u32 = 2;
pub const LIGHTNING_GDI_GRADIENT_COORDINATE_LIMIT: u32 = 2 * LIGHTNING_GDI_MAX_DIMENSION;
pub const LIGHTNING_GDI_RASTER_LEGACY_VERSION: u32 = 2;
pub const LIGHTNING_GDI_RASTER_VERSION: u32 = 3;

pub const LIGHTNING_GDI_PATTERN_NONE: u32 = 0;
pub const LIGHTNING_GDI_PATTERN_SOLID: u32 = 1;
pub const LIGHTNING_GDI_PATTERN_TILE: u32 = 2;
pub const LIGHTNING_GDI_MASK_NONE: u32 = 0;
pub const LIGHTNING_GDI_MASK_MONO1: u32 = 1;
pub const LIGHTNING_GDI_MASK_COVERAGE8: u32 = 2;
pub const LIGHTNING_GDI_MASK_SPACE_NONE: u32 = 0;
pub const LIGHTNING_GDI_MASK_SPACE_DESTINATION: u32 = 1;
pub const LIGHTNING_GDI_MASK_SPACE_SOURCE: u32 = 2;

pub const LIGHTNING_GDI_RASTER_MIRROR_X: u32 = 1;
pub const LIGHTNING_GDI_RASTER_MIRROR_Y: u32 = 2;
pub const LIGHTNING_GDI_RASTER_COLOR_KEY: u32 = 4;
pub const LIGHTNING_GDI_RASTER_ALPHA_BLEND: u32 = 8;
pub const LIGHTNING_GDI_RASTER_SOURCE_ALPHA: u32 = 16;
pub const LIGHTNING_GDI_RASTER_SOURCE_32BPP: u32 = 32;
pub const LIGHTNING_GDI_RASTER_GUARDED_SOURCE: u32 = 64;
pub const LIGHTNING_GDI_RASTER_INVALID_LEFT: u32 = 128;
pub const LIGHTNING_GDI_RASTER_INVALID_TOP: u32 = 256;
pub const LIGHTNING_GDI_RASTER_FLAGS: u32 = 511;

pub const LIGHTNING_GDI_STRETCH_NONE: u32 = 0;
pub const LIGHTNING_GDI_STRETCH_COLORONCOLOR: u32 = 1;
pub const LIGHTNING_GDI_CLIP_BYTES: usize = LIGHTNING_DISPLAY_RECT_BYTES;
pub const LIGHTNING_GDI_MAX_METADATA_BYTES: usize = LIGHTNING_GDI_COMMAND_BYTES
    + LIGHTNING_GDI_RASTER_BYTES
    + LIGHTNING_GDI_MAX_RECTS * LIGHTNING_GDI_CLIP_BYTES;

pub const LIGHTNING_GDI_REG_MAGIC: u32 = 0x400;
pub const LIGHTNING_GDI_REG_VERSION: u32 = 0x404;
pub const LIGHTNING_GDI_REG_CAPABILITIES: u32 = 0x408;
pub const LIGHTNING_GDI_REG_COMMAND: u32 = 0x40c;
pub const LIGHTNING_GDI_REG_STATUS: u32 = 0x410;
pub const LIGHTNING_GDI_REG_RESULT: u32 = 0x414;
pub const LIGHTNING_GDI_REG_ACCEPTED_SEQUENCE: u32 = 0x418;
pub const LIGHTNING_GDI_REG_COMPLETED_SEQUENCE: u32 = 0x41c;
pub const LIGHTNING_GDI_REG_EPOCH: u32 = 0x420;
pub const LIGHTNING_GDI_REG_MODE_GENERATION: u32 = 0x424;
pub const LIGHTNING_GDI_REG_CANVAS_REVISION: u32 = 0x428;
pub const LIGHTNING_GDI_REG_WIDTH: u32 = 0x42c;
pub const LIGHTNING_GDI_REG_HEIGHT: u32 = 0x430;
pub const LIGHTNING_GDI_REG_MAX_PIXEL_BYTES: u32 = 0x434;
pub const LIGHTNING_GDI_REG_READBACK_SEQUENCE: u32 = 0x438;
pub const LIGHTNING_GDI_REG_TRANSFER_BYTES: u32 = 0x43c;
pub const LIGHTNING_GDI_REG_PUBLISHED_SEQUENCE: u32 = 0x440;
pub const LIGHTNING_GDI_REG_PUBLISHED_EPOCH: u32 = 0x444;
pub const LIGHTNING_GDI_REG_PUBLISHED_MODE_GENERATION: u32 = 0x448;
pub const LIGHTNING_GDI_REG_FLAGS: u32 = 0x44c;
pub const LIGHTNING_GDI_REG_RESET_GENERATION: u32 = 0x450;
pub const LIGHTNING_GDI_REG_IRQ: u32 = 0x454;
pub const LIGHTNING_GDI_REG_IRQ_ENABLE: u32 = 0x458;
pub const LIGHTNING_GDI_REG_CONSUMED_SEQUENCE: u32 = 0x45c;
pub const LIGHTNING_GDI_REG_CONSUMED_EPOCH: u32 = 0x460;
pub const LIGHTNING_GDI_REG_CONSUMED_MODE_GENERATION: u32 = 0x464;
pub const LIGHTNING_GDI_REG_PRESENTATION_FLAGS: u32 = 0x468;
pub const LIGHTNING_GDI_END: u32 = 0x46c;

pub const LIGHTNING_GDI_PRESENTATION_SUPPORTED: u32 = 1;
pub const LIGHTNING_GDI_PRESENTATION_PENDING: u32 = 2;
pub const LIGHTNING_GDI_PRESENTATION_FAILED: u32 = 4;
pub const LIGHTNING_GDI_PRESENTATION_CONSUMER_CLOCK: u32 = 8;

pub const LIGHTNING_GDI_IRQ_COMPLETED: u32 = 1;
pub const LIGHTNING_GDI_IRQ_RETIRED: u32 = 2;
pub const LIGHTNING_GDI_IRQ_LOST: u32 = 4;
pub const LIGHTNING_GDI_IRQ_MASK: u32 =
    LIGHTNING_GDI_IRQ_COMPLETED | LIGHTNING_GDI_IRQ_RETIRED | LIGHTNING_GDI_IRQ_LOST;

pub const LIGHTNING_GDI_FLAG_READY: u32 = 1;
pub const LIGHTNING_GDI_FLAG_RESETTING: u32 = 2;
pub const LIGHTNING_GDI_FLAG_POISONED: u32 = 4;
pub const LIGHTNING_GDI_FLAG_RETIRED: u32 = 8;

pub const LIGHTNING_GDI_SUBMIT: u32 = 1;
pub const LIGHTNING_GDI_RESET: u32 = 2;
pub const LIGHTNING_GDI_FLUSH: u32 = 3;

pub const LIGHTNING_GDI_IDLE: u32 = 0;
pub const LIGHTNING_GDI_ACCEPTED: u32 = 1;
pub const LIGHTNING_GDI_REJECTED: u32 = 2;
pub const LIGHTNING_GDI_LOST: u32 = 3;

pub const LIGHTNING_GDI_OK: u32 = 0;
pub const LIGHTNING_GDI_BAD_PACKET: u32 = 1;
pub const LIGHTNING_GDI_STALE_MODE: u32 = 2;
pub const LIGHTNING_GDI_BAD_SEQUENCE: u32 = 3;
pub const LIGHTNING_GDI_BUSY: u32 = 4;
pub const LIGHTNING_GDI_UNSUPPORTED: u32 = 5;
pub const LIGHTNING_GDI_NOT_READY: u32 = 6;
pub const LIGHTNING_GDI_NO_MEMORY: u32 = 7;
pub const LIGHTNING_GDI_GPU_FAILURE: u32 = 8;
pub const LIGHTNING_GDI_BATCH_INCOMPLETE: u32 = 9;

pub const LIGHTNING_GDI_BIND: u32 = 1;
pub const LIGHTNING_GDI_FILL: u32 = 2;
pub const LIGHTNING_GDI_COPY: u32 = 3;
pub const LIGHTNING_GDI_UPLOAD: u32 = 4;
pub const LIGHTNING_GDI_BLEND_UPLOAD: u32 = 5;
pub const LIGHTNING_GDI_READBACK: u32 = 6;
pub const LIGHTNING_GDI_FENCE: u32 = 7;
pub const LIGHTNING_GDI_ROP3: u32 = 8;
pub const LIGHTNING_GDI_RASTER: u32 = 9;
pub const LIGHTNING_GDI_BEGIN_GROUP: u32 = 10;
pub const LIGHTNING_GDI_END_GROUP: u32 = 11;
pub const LIGHTNING_GDI_GRADIENT: u32 = 12;
pub const LIGHTNING_GDI_EXTERNAL_IMAGE: u32 = 13;
pub const LIGHTNING_GDI_SURFACE_CREATE: u32 = 14;
pub const LIGHTNING_GDI_SURFACE_DESTROY: u32 = 15;

pub const LIGHTNING_GDI_CAP_ROP3: u32 = 256;
pub const LIGHTNING_GDI_CAP_RASTER: u32 = 512;
pub const LIGHTNING_GDI_CAP_MONO_MASK: u32 = 1024;
pub const LIGHTNING_GDI_CAP_PATTERN_TILE: u32 = 2048;
pub const LIGHTNING_GDI_CAP_TEXT: u32 = 4096;
pub const LIGHTNING_GDI_CAP_GROUPS: u32 = 8192;
pub const LIGHTNING_GDI_CAP_STRETCH: u32 = 16384;
pub const LIGHTNING_GDI_CAP_MIRROR: u32 = 32768;
pub const LIGHTNING_GDI_CAP_TRANSPARENT: u32 = 65536;
pub const LIGHTNING_GDI_CAP_STRETCH_ALPHA: u32 = 131_072;
pub const LIGHTNING_GDI_CAP_GUARDED_SOURCE: u32 = 262_144;
pub const LIGHTNING_GDI_CAP_GRADIENT: u32 = 524_288;
pub const LIGHTNING_GDI_CAP_COMPLETION_IRQ: u32 = 1_048_576;
pub const LIGHTNING_GDI_CAP_CONSUMER_RECEIPTS: u32 = 2_097_152;
pub const LIGHTNING_GDI_CAP_EXTERNAL_IMAGE: u32 = 4_194_304;
pub const LIGHTNING_GDI_CAP_STRETCH_MASK: u32 = 8_388_608;
pub const LIGHTNING_GDI_CAP_EXTERNAL_MAILBOX: u32 = 16_777_216;
pub const LIGHTNING_GDI_CAP_SURFACES: u32 = 33_554_432;
pub const LIGHTNING_GDI_MAX_SURFACES: usize = 64;
pub const LIGHTNING_GDI_MAX_SURFACE_BYTES: u64 = 67_108_864;
pub const LIGHTNING_GDI_SURFACE_TARGET_MASK: u32 = 255;
pub const LIGHTNING_GDI_SURFACE_SOURCE_SHIFT: u32 = 8;
pub const LIGHTNING_GDI_SURFACE_SELECTORS: u32 = 65535;
pub const LIGHTNING_GDI_BASE_CAPABILITIES: u32 = 255;
pub const LIGHTNING_GDI_CAPABILITIES: u32 = LIGHTNING_GDI_BASE_CAPABILITIES
    | LIGHTNING_GDI_CAP_ROP3
    | LIGHTNING_GDI_CAP_RASTER
    | LIGHTNING_GDI_CAP_MONO_MASK
    | LIGHTNING_GDI_CAP_PATTERN_TILE
    | LIGHTNING_GDI_CAP_TEXT
    | LIGHTNING_GDI_CAP_GROUPS
    | LIGHTNING_GDI_CAP_STRETCH
    | LIGHTNING_GDI_CAP_MIRROR
    | LIGHTNING_GDI_CAP_TRANSPARENT
    | LIGHTNING_GDI_CAP_STRETCH_ALPHA
    | LIGHTNING_GDI_CAP_GUARDED_SOURCE
    | LIGHTNING_GDI_CAP_GRADIENT
    | LIGHTNING_GDI_CAP_STRETCH_MASK
    | LIGHTNING_GDI_CAP_SURFACES;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LightningGdiCommand {
    pub magic: u32,
    pub version: u32,
    pub opcode: u32,
    pub flags: u32,
    pub mode_generation: u32,
    pub epoch: u32,
    pub sequence: u32,
    pub reference: u32,
    pub destination: LightningDisplayRect,
    pub source_x: u32,
    pub source_y: u32,
    pub color: u32,
    pub constant_alpha: u32,
    pub clip_count: u32,
    pub pixel_bytes: u32,
    pub batch: LightningDisplayRect,
    pub metadata_bytes: u32,
    pub surfaces: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LightningGdiSignedRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LightningGdiExternalImage {
    pub size: u32,
    pub version: u32,
    pub context: u64,
    pub resource: u64,
    pub lease: u64,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub offset: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LightningGdiGradientVertex {
    pub x: i32,
    pub y: i32,
    pub red_green: u32,
    pub blue: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LightningGdiGradientOperands {
    pub size: u32,
    pub version: u32,
    pub mode: u32,
    pub reserved: u32,
    pub vertices: [LightningGdiGradientVertex; 3],
    pub origin_x: i32,
    pub origin_y: i32,
    pub extents: LightningGdiSignedRect,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LightningGdiRasterOperands {
    pub size: u32,
    pub version: u32,
    pub source_kind: u32,
    pub pattern_kind: u32,
    pub source_rect: LightningDisplayRect,
    pub source_offset: u32,
    pub source_bytes: u32,
    pub source_stride: u32,
    pub mask_kind: u32,
    pub mask_space: u32,
    pub mask_offset: u32,
    pub mask_bytes: u32,
    pub mask_stride: u32,
    pub mask_width: u32,
    pub mask_height: u32,
    pub pattern_width: u32,
    pub pattern_height: u32,
    pub pattern_origin_x: i32,
    pub pattern_origin_y: i32,
    pub pattern_offset: u32,
    pub pattern_bytes: u32,
    pub pattern_stride: u32,
    pub solid_color: u32,
    pub foreground_rop: u32,
    pub background_rop: u32,
    pub stretch_mode: u32,
    pub raster_flags: u32,
    pub color_key: u32,
    pub constant_alpha: u32,
    pub original_destination: LightningGdiSignedRect,
}

// ── lightning-gdi-host.h / controller / publication / runtime ───────────────

pub type LightningGdiExternalLookup = Option<
    unsafe extern "C" fn(
        opaque: *mut c_void,
        image: *const LightningGdiExternalImage,
        texture: *mut u32,
    ) -> bool,
>;

pub const LIGHTNING_GDI_GPU_UPLOAD_SLOTS: usize = 3;
pub const LIGHTNING_GDI_PUBLICATION_CONSUMERS: usize = 8;

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LightningGdiGpuResult {
    Ready = 0,
    Pending = 1,
    Unavailable = 2,
    Invalid = 3,
    Lost = 4,
    Busy = 5,
    NoMemory = 6,
    SourceGone = 7,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LightningGdiGpuImage {
    pub texture: u32,
    pub framebuffer: u32,
    pub width: u32,
    pub height: u32,
    pub y_0_top: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LightningGdiGpuDiagnostics {
    pub fill_batches: u64,
    pub copy_batches: u64,
    pub external_image_batches: u64,
    pub upload_batches: u64,
    pub blend_batches: u64,
    pub rop3_batches: u64,
    pub raster_batches: u64,
    pub glyph_batches: u64,
    pub gradient_batches: u64,
    pub uploaded_bytes: u64,
    pub upload_staging_busy: u64,
    pub readback_bytes: u64,
    pub observed_fence: u64,
    pub publication_copied_pixels: u64,
    pub publication_copied_bytes: u64,
    pub publication_full_snapshots: u64,
    pub publication_partial_snapshots: u64,
    pub surface_creates: u64,
    pub surface_destroys: u64,
    pub surface_live: u64,
    pub surface_bytes: u64,
    pub surface_batches: u64,
    pub publication_damage_pixels: u64,
    pub external_image_missing: u64,
    pub gl_error: u32,
    pub renderer: [c_char; 160],
    pub vendor: [c_char; 96],
    pub render_node: [c_char; 160],
}

impl Default for LightningGdiGpuDiagnostics {
    fn default() -> Self {
        Self {
            fill_batches: 0,
            copy_batches: 0,
            external_image_batches: 0,
            upload_batches: 0,
            blend_batches: 0,
            rop3_batches: 0,
            raster_batches: 0,
            glyph_batches: 0,
            gradient_batches: 0,
            uploaded_bytes: 0,
            upload_staging_busy: 0,
            readback_bytes: 0,
            observed_fence: 0,
            publication_copied_pixels: 0,
            publication_copied_bytes: 0,
            publication_full_snapshots: 0,
            publication_partial_snapshots: 0,
            surface_creates: 0,
            surface_destroys: 0,
            surface_live: 0,
            surface_bytes: 0,
            surface_batches: 0,
            publication_damage_pixels: 0,
            external_image_missing: 0,
            gl_error: 0,
            renderer: [0; 160],
            vendor: [0; 96],
            render_node: [0; 160],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LightningGdiFrame {
    pub mode_generation: u32,
    pub epoch: u32,
    pub revision: u32,
    pub width: u32,
    pub height: u32,
    pub damage: LightningDisplayRect,
    pub damage_count: u32,
    pub damage_rects: [LightningDisplayRect; LIGHTNING_GDI_MAX_RECTS],
}

impl Default for LightningGdiFrame {
    fn default() -> Self {
        Self {
            mode_generation: 0,
            epoch: 0,
            revision: 0,
            width: 0,
            height: 0,
            damage: LightningDisplayRect::default(),
            damage_count: 0,
            damage_rects: [LightningDisplayRect::default(); LIGHTNING_GDI_MAX_RECTS],
        }
    }
}

pub const LIGHTNING_GDI_CONSUMER_SUCCESS: u32 = 1;
pub const LIGHTNING_GDI_CONSUMER_REJECTED: u32 = 2;
pub const LIGHTNING_GDI_CONSUMER_CANCELLED: u32 = 3;
pub const LIGHTNING_GDI_CONSUMER_REPLAYED: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct LightningGdiUiOps {
    pub supported: Option<unsafe extern "C" fn(opaque: *mut c_void) -> bool>,
    pub make_current: Option<unsafe extern "C" fn(opaque: *mut c_void) -> bool>,
    pub sharing:
        Option<unsafe extern "C" fn(opaque: *mut c_void, producer_fence: *mut c_void) -> bool>,
    pub publish: Option<
        unsafe extern "C" fn(
            opaque: *mut c_void,
            image: *const LightningGdiGpuImage,
            frame: *const LightningGdiFrame,
            producer_fence: *mut c_void,
            fences: *mut *mut c_void,
            capacity: usize,
            count: *mut usize,
            presentation_serial: u64,
        ) -> bool,
    >,
    pub detach: Option<
        unsafe extern "C" fn(
            opaque: *mut c_void,
            fences: *mut *mut c_void,
            capacity: usize,
            count: *mut usize,
        ) -> bool,
    >,
    pub failure: Option<
        unsafe extern "C" fn(
            opaque: *mut c_void,
            stage: *const c_char,
            result: u32,
            pool_stage: u32,
            pool_gl_error: u32,
        ),
    >,
    pub interrupt:
        Option<unsafe extern "C" fn(opaque: *mut c_void, asserted: bool, retrigger: bool)>,
    pub presentation_supported: Option<unsafe extern "C" fn(opaque: *mut c_void) -> bool>,
    pub consumer_paced: Option<unsafe extern "C" fn(opaque: *mut c_void) -> bool>,
    pub cancel_presentation: Option<unsafe extern "C" fn(opaque: *mut c_void)>,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LightningGdiPresentDiagnostics {
    pub replaceable: u64,
    pub superseded: u64,
    pub hold_expired: u64,
    pub flush_requests: u64,
    pub deferred_wakes: u64,
    pub mailbox: bool,
}

// ── lightning-cursor-gpu.h ──────────────────────────────────────────────────

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LightningCursorGpuResult {
    Ready = 0,
    Pending = 1,
    Rejected = 2,
    Lost = 3,
}

pub const LIGHTNING_CURSOR_GPU_FAILURE_NONE: u32 = 0;
pub const LIGHTNING_CURSOR_GPU_FAILURE_HARDWARE_CONTEXT: u32 = 1;
pub const LIGHTNING_CURSOR_GPU_FAILURE_SHADER_COMPILE: u32 = 2;
pub const LIGHTNING_CURSOR_GPU_FAILURE_PROGRAM_LINK: u32 = 3;
pub const LIGHTNING_CURSOR_GPU_FAILURE_UNIFORMS: u32 = 4;
pub const LIGHTNING_CURSOR_GPU_FAILURE_ALLOCATION: u32 = 5;
pub const LIGHTNING_CURSOR_GPU_FAILURE_CONTEXT_MISMATCH: u32 = 6;
pub const LIGHTNING_CURSOR_GPU_FAILURE_UPLOAD: u32 = 7;
pub const LIGHTNING_CURSOR_GPU_FAILURE_DRAW_OR_FENCE: u32 = 8;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LightningCursorGpuViewport {
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub widget_width: u32,
    pub widget_height: u32,
    pub device_scale: u32,
    pub scale_x: f64,
    pub scale_y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LightningCursorGpuDiagnostics {
    pub uploads: u64,
    pub draws: u64,
    pub moves: u64,
    pub completed_receipts: u64,
    pub gl_error: u32,
    pub preexisting_gl_error: u32,
    pub failure_stage: u32,
    pub gl_version: u32,
    pub egl_error: u32,
    pub desktop_gl: bool,
    pub egl_context: bool,
    pub renderer: [c_char; 160],
    pub visible: bool,
}

impl Default for LightningCursorGpuDiagnostics {
    fn default() -> Self {
        Self {
            uploads: 0,
            draws: 0,
            moves: 0,
            completed_receipts: 0,
            gl_error: 0,
            preexisting_gl_error: 0,
            failure_stage: 0,
            gl_version: 0,
            egl_error: 0,
            desktop_gl: false,
            egl_context: false,
            renderer: [0; 160],
            visible: false,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LightningCursorGpuPublication {
    pub hotspot_x: i32,
    pub hotspot_y: i32,
    pub enabled: bool,
    pub moved: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LightningCursorGpuRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

// Compile-time ABI layout invariants matching the C headers.
const _: () = assert!(size_of::<LightningDisplayRect>() == LIGHTNING_DISPLAY_RECT_BYTES);
const _: () = assert!(size_of::<LightningGdiCommand>() == LIGHTNING_GDI_COMMAND_BYTES);
const _: () = assert!(size_of::<LightningGdiRasterOperands>() == LIGHTNING_GDI_RASTER_BYTES);
const _: () = assert!(size_of::<LightningGdiGradientOperands>() == LIGHTNING_GDI_GRADIENT_BYTES);
const _: () =
    assert!(size_of::<LightningGdiExternalImage>() == LIGHTNING_GDI_EXTERNAL_IMAGE_BYTES);
const _: () = assert!(
    offset_of!(LightningGdiExternalImage, context) == 8
        && offset_of!(LightningGdiExternalImage, resource) == 16
        && offset_of!(LightningGdiExternalImage, lease) == 24
        && offset_of!(LightningGdiExternalImage, width) == 32
);
const _: () = assert!(LIGHTNING_GDI_GRADIENT_BYTES <= LIGHTNING_GDI_RASTER_BYTES);
const _: () = assert!(LIGHTNING_GDI_MAX_METADATA_BYTES <= LIGHTNING_GDI_PIXEL_OFFSET);
const _: () = assert!(
    (LIGHTNING_GDI_MAX_DIMENSION as u64)
        * (LIGHTNING_GDI_MAX_DIMENSION as u64)
        * (LIGHTNING_GDI_PIXEL_BYTES as u64)
        <= LIGHTNING_GDI_TRANSFER_OFFSET as u64
);
const _: () = assert!(
    (LIGHTNING_GDI_TRANSFER_OFFSET as u64) + (LIGHTNING_GDI_TRANSFER_BYTES as u64)
        <= LIGHTNING_MEMORY_ARENA_BYTES as u64
);
const _: () = assert!(
    LIGHTNING_DISPLAY_END <= LIGHTNING_GDI_REG_MAGIC
        && LIGHTNING_GDI_END <= LIGHTNING_DISPLAY_DAMAGE_OFFSET
);
const _: () = assert!(LIGHTNING_GDI_SOURCE_ALPHA == 1 && LIGHTNING_GDI_SOURCE_32BPP == 2);
const _: () = assert!(
    LIGHTNING_GDI_MASK_MONO1 == 1
        && LIGHTNING_GDI_MASK_COVERAGE8 == 2
        && LIGHTNING_GDI_PATTERN_TILE == 2
);
const _: () = assert!(
    LIGHTNING_GDI_RASTER_MIRROR_X == 1
        && LIGHTNING_GDI_RASTER_MIRROR_Y == 2
        && LIGHTNING_GDI_RASTER_COLOR_KEY == 4
        && LIGHTNING_GDI_MASK_SPACE_SOURCE == 2
);
const _: () = assert!(
    LIGHTNING_GDI_GRADIENT_RECT_H == 0
        && LIGHTNING_GDI_GRADIENT_RECT_V == 1
        && LIGHTNING_GDI_GRADIENT_TRIANGLE == 2
);
