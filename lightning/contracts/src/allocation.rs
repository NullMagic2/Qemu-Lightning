//! Module: lightning.contracts.allocation
//! Purpose: Share the private WDDM allocation descriptor, standard-allocation builder,
//! and D3D12 native buffer/image share contracts across KMD and UMD.
//! Created: 2026-10-09

use crate::{adapter, memory, scanout};

pub const ENGINE_ORDINAL: u32 = 0;
pub const ENGINE_AFFINITY: u32 = 1 << ENGINE_ORDINAL;
pub const NODE_ORDINAL: u32 = 0;
pub const PRIVATE_MAGIC: u32 = 0x474c5150;
pub const PRIVATE_VERSION: u32 = adapter::RENDER_PROTOCOL_VERSION;
pub const RESOURCE_RGBA8: u32 = 0;
pub const RESOURCE_BUFFER: u32 = 1;
pub const RESOURCE_SHARED_PRIMARY: u32 = 2;
pub const FORMAT_RGBA8: u32 = 0;
pub const FORMAT_BGRA8: u32 = 1;
pub const COLOR_BYTES: u32 = scanout::PIXEL_BYTES;
pub const MAX_DIMENSION: u32 = adapter::MAXIMUM_DIMENSION;
pub use memory::PAGE_BYTES;
pub const MAX_ALLOCATION_BYTES: u64 =
    MAX_DIMENSION as u64 * MAX_DIMENSION as u64 * COLOR_BYTES as u64;
pub const BUDGET_BYTES: u64 = memory::SEGMENT_BYTES;
pub const MAX_PENDING_JOBS: usize = 64;
pub const MAX_PAGING_CAPACITY: usize = 2 * MAX_PENDING_JOBS;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AllocationDesc {
    pub magic: u32,
    pub version: u32,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    pub kind: u32,
    pub shared_id: u32,
    pub logical_bytes: u64,
    pub pitch: u32,
    pub format: u32,
    pub image_format: u32,
    pub levels: u32,
    pub layers: u32,
    pub primary_format: u32,
    pub refresh_numerator: u32,
    pub refresh_denominator: u32,
    pub reserved: u32,
}

impl AllocationDesc {
    /// Construct and validate a standard staging, shadow, or shared-primary allocation
    /// (converted from C `QlgMiniportStandardAllocation` in `miniport_contracts.c`).
    pub fn standard(
        kind: u32,
        width: u32,
        height: u32,
        primary_format: u32,
        refresh_numerator: u32,
        refresh_denominator: u32,
    ) -> Option<Self> {
        if !matches!(kind, RESOURCE_RGBA8 | RESOURCE_SHARED_PRIMARY) {
            return None;
        }
        let pitch = width.checked_mul(COLOR_BYTES)?;
        let logical_bytes = u64::from(pitch).checked_mul(u64::from(height))?;
        if logical_bytes == 0 || logical_bytes > MAX_ALLOCATION_BYTES {
            return None;
        }
        let bytes = logical_bytes.div_ceil(PAGE_BYTES) * PAGE_BYTES;
        let desc = Self {
            magic: PRIVATE_MAGIC,
            version: PRIVATE_VERSION,
            bytes,
            width,
            height,
            kind,
            shared_id: 0,
            logical_bytes,
            pitch,
            format: FORMAT_BGRA8,
            image_format: 0,
            levels: 0,
            layers: 0,
            primary_format: if kind == RESOURCE_SHARED_PRIMARY {
                primary_format
            } else {
                0
            },
            refresh_numerator: if kind == RESOURCE_SHARED_PRIMARY {
                refresh_numerator
            } else {
                0
            },
            refresh_denominator: if kind == RESOURCE_SHARED_PRIMARY {
                refresh_denominator
            } else {
                0
            },
            reserved: 0,
        };
        desc.valid().then_some(desc)
    }

    pub fn valid(&self) -> bool {
        self.magic == PRIVATE_MAGIC
            && self.version == PRIVATE_VERSION
            && self.bytes != 0
            && self.bytes <= MAX_ALLOCATION_BYTES
            && self.reserved == 0
            && self.logical_bytes > 0
            && self.logical_bytes <= MAX_ALLOCATION_BYTES
            && self.bytes == self.logical_bytes.div_ceil(PAGE_BYTES) * PAGE_BYTES
            && match self.kind {
                RESOURCE_RGBA8 | RESOURCE_SHARED_PRIMARY => {
                    self.width > 0
                        && self.height > 0
                        && self.width <= MAX_DIMENSION
                        && self.height <= MAX_DIMENSION
                        && matches!(self.format, FORMAT_RGBA8 | FORMAT_BGRA8)
                        && self.pitch >= self.width * COLOR_BYTES
                        && self.pitch % COLOR_BYTES == 0
                        && self.logical_bytes == u64::from(self.pitch) * u64::from(self.height)
                        && (self.kind != RESOURCE_RGBA8 || self.pitch == self.width * COLOR_BYTES)
                }
                RESOURCE_BUFFER => {
                    self.width == 0
                        && self.height == 0
                        && self.pitch == 0
                        && self.format == FORMAT_RGBA8
                }
                _ => false,
            }
    }
}

pub const NATIVE_IMAGE_SHARE_MAGIC: u32 = 0x494e4c51;
pub const NATIVE_IMAGE_SHARE_VERSION: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct NativeImageShare {
    pub magic: u32,
    pub version: u32,
    pub heap_bytes: u64,
    pub alignment: u64,
    pub width: u64,
    pub linear_offset: u64,
    pub row_pitch: u64,
    pub depth_pitch: u64,
    pub array_pitch: u64,
    pub height: u32,
    pub depth_or_array: u32,
    pub resource_type: u32,
    pub format: u32,
    pub mip_levels: u32,
    pub sample_count: u32,
    pub sample_quality: u32,
    pub resource_flags: u32,
    pub initial_state: u32,
    pub layout: u32,
    pub linear_layout: u32,
    pub memory_pool: u32,
    pub cpu_page: u32,
    pub heap_flags: u32,
    pub creation_node: u32,
    pub visible_node: u32,
    pub image_usage: u32,
    pub memory_type_index: u32,
    pub vk_format: u32,
    pub vk_flags: u32,
    pub vk_usage: u32,
    pub reserved: u32,
}

pub fn visit_native_image_share(mut output: impl FnMut(&str, &str, usize)) {
    macro_rules! fields {
        ($($name:ident:$ty:ident),*) => {
            $(output(stringify!($name), stringify!($ty), core::mem::offset_of!(NativeImageShare, $name));)*
        };
    }
    fields!(
        magic:u32, version:u32, heap_bytes:u64, alignment:u64, width:u64,
        linear_offset:u64, row_pitch:u64, depth_pitch:u64, array_pitch:u64,
        height:u32, depth_or_array:u32, resource_type:u32, format:u32, mip_levels:u32, sample_count:u32, sample_quality:u32,
        resource_flags:u32, initial_state:u32, layout:u32, linear_layout:u32,
        memory_pool:u32, cpu_page:u32, heap_flags:u32, creation_node:u32, visible_node:u32,
        image_usage:u32, memory_type_index:u32, vk_format:u32, vk_flags:u32, vk_usage:u32, reserved:u32
    );
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct NativeImageAllocationDesc {
    pub allocation: AllocationDesc,
    pub native: NativeImageShare,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct NativePrimaryLayout {
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub format: u32,
    pub offset: u32,
    pub shared_id: u32,
}

impl NativeImageAllocationDesc {
    pub fn valid(&self) -> bool {
        let a = &self.allocation;
        let n = &self.native;
        let largest = n
            .width
            .max(n.height as u64)
            .max(if n.resource_type == 4 {
                n.depth_or_array as u64
            } else {
                1
            });
        let read_mask = 0x8c0 | if n.resource_flags & 2 != 0 { 0x20 } else { 0 };
        a.valid()
            && a.kind == RESOURCE_BUFFER
            && a.logical_bytes == a.bytes
            && a.shared_id > 0
            && a.shared_id <= i32::MAX as u32
            && a.primary_format == 0
            && a.refresh_numerator == 0
            && a.refresh_denominator == 0
            && n.magic == NATIVE_IMAGE_SHARE_MAGIC
            && n.version == NATIVE_IMAGE_SHARE_VERSION
            && n.reserved == 0
            && n.heap_bytes == a.bytes
            && n.heap_bytes % NATIVE_HEAP_ALIGNMENT == 0
            && matches!(n.alignment, 0 | NATIVE_HEAP_ALIGNMENT | 0x400000)
            && (n.alignment != 0x400000 || n.heap_bytes % 0x400000 == 0)
            && n.width > 0
            && n.width <= MAX_DIMENSION as u64
            && n.height > 0
            && n.height <= MAX_DIMENSION
            && (1..=2048).contains(&n.depth_or_array)
            && matches!(n.resource_type, 2..=4)
            && (n.resource_type != 2 || n.height == 1)
            && (n.resource_type != 4 || (n.width <= 2048 && n.height <= 2048))
            && n.format > 0
            && a.image_format == n.format
            && a.levels == n.mip_levels
            && a.layers == if n.resource_type == 4 { 1 } else { n.depth_or_array }
            && n.mip_levels > 0
            && n.mip_levels <= u64::BITS - largest.leading_zeros()
            && matches!(n.sample_count, 1 | 2 | 4 | 8 | 16)
            && (n.sample_count == 1 || (n.resource_type == 3 && n.mip_levels == 1))
            && (n.sample_quality == 0 || (n.sample_count > 1 && n.sample_quality == u32::MAX))
            && n.resource_flags & !0x1b == 0
            && (n.resource_flags & 8 == 0
                || (n.sample_count == 1 && n.resource_flags & 2 == 0 && n.image_usage != 2))
            && (matches!(
                n.initial_state,
                0 | 4 | 8 | 0x10 | 0x400 | 0x800 | 0x1000 | 0x2000
            ) || (n.initial_state != 0
                && n.initial_state & !read_mask == 0
                && (n.initial_state & 0xc0 == 0 || n.resource_flags & 0x10 != 0)))
            && (n.layout == 0x100 || (n.layout == 1 && n.linear_layout == 1))
            && n.linear_layout <= 1
            && (if n.linear_layout == 0 {
                [n.linear_offset, n.row_pitch, n.depth_pitch, n.array_pitch] == [0; 4]
            } else {
                n.mip_levels == 1
                    && n.sample_count == 1
                    && n.row_pitch > 0
                    && n.row_pitch <= a.bytes
                    && n.linear_offset < a.bytes
                    && n.depth_pitch <= a.bytes
                    && n.array_pitch <= a.bytes
            })
            && matches!(n.memory_pool, 0 | 1)
            && n.cpu_page == 0
            && matches!(n.heap_flags, 0 | 2 | 0x10 | 0x20 | 0x22 | 0x30)
            && (n.heap_flags & 0x10 == 0 || n.memory_pool == 1)
            && (n.heap_flags & 0x10 == 0 || self.primary_geometry().is_some())
            && n.creation_node <= 1
            && n.visible_node <= 1
            && matches!(n.image_usage, 1..=3)
            && n.memory_type_index < 32
            && n.vk_format > 0
            && n.vk_flags & !0x38 == 0
            && n.vk_usage & 3 == 3
            && n.vk_usage & !0x3f == 0
    }

    fn primary_geometry(&self) -> Option<NativePrimaryLayout> {
        let n = &self.native;
        let format = match (n.format, n.vk_format) {
            (28, 37) | (29, 43) => FORMAT_RGBA8,
            (87, 44) | (91, 50) => FORMAT_BGRA8,
            _ => return None,
        };
        if n.heap_flags & 0x10 == 0
            || n.linear_layout != 1
            || n.resource_type != 3
            || n.depth_or_array != 1
            || n.mip_levels != 1
            || n.sample_count != 1
            || n.sample_quality != 0
            || n.width > MAX_DIMENSION as u64
            || n.row_pitch > u32::MAX as u64
            || n.linear_offset > u32::MAX as u64
            || n.vk_usage & 0x10 == 0
            || !scanout::valid_geometry_bounded(
                n.width as u32,
                n.height,
                n.row_pitch as u32,
                n.linear_offset as u32,
                n.heap_bytes,
                MAX_DIMENSION,
            )
        {
            return None;
        }
        Some(NativePrimaryLayout {
            width: n.width as u32,
            height: n.height,
            pitch: n.row_pitch as u32,
            format,
            offset: n.linear_offset as u32,
            shared_id: self.allocation.shared_id,
        })
    }

    pub fn primary_layout(&self) -> Option<NativePrimaryLayout> {
        if self.valid() {
            self.primary_geometry()
        } else {
            None
        }
    }

    pub fn matches(&self, other: &Self) -> bool {
        self.valid() && other.valid() && self == other
    }
}

pub const NATIVE_BUFFER_SHARE_MAGIC: u32 = 0x424e4c51;
pub const NATIVE_BUFFER_SHARE_VERSION: u32 = 1;
pub const NATIVE_BUFFER_SHARE_REUSABLE_VERSION: u32 = 2;
pub const NATIVE_BUFFER_MEMORY_REUSABLE: u32 = 1;
pub const NATIVE_HEAP_ALIGNMENT: u64 = 65536;

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct NativeBufferShare {
    pub magic: u32,
    pub version: u32,
    pub heap_bytes: u64,
    pub alignment: u64,
    pub width: u64,
    pub allocation_size: u64,
    pub memory_pool: u32,
    pub cpu_page: u32,
    pub heap_flags: u32,
    pub creation_node: u32,
    pub visible_node: u32,
    pub resource_flags: u32,
    pub buffer_kind: u32,
    pub memory_type_index: u32,
    pub buffer_usage: u32,
    pub reserved: u32,
}

pub fn visit_native_buffer_share(mut output: impl FnMut(&str, &str, usize)) {
    macro_rules! fields {
        ($($name:ident:$ty:ident),*) => {
            $(output(stringify!($name), stringify!($ty), core::mem::offset_of!(NativeBufferShare, $name));)*
        };
    }
    fields!(
        magic:u32, version:u32, heap_bytes:u64, alignment:u64, width:u64, allocation_size:u64,
        memory_pool:u32, cpu_page:u32, heap_flags:u32, creation_node:u32, visible_node:u32,
        resource_flags:u32, buffer_kind:u32, memory_type_index:u32, buffer_usage:u32, reserved:u32
    );
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct NativeBufferAllocationDesc {
    pub allocation: AllocationDesc,
    pub native: NativeBufferShare,
}

impl NativeBufferAllocationDesc {
    pub fn valid(&self) -> bool {
        let a = &self.allocation;
        let n = &self.native;
        let buffer_usage_valid = match n.buffer_kind {
            1 => matches!(n.buffer_usage & !0xc, 0x201f3 | 0x219f3),
            2 => n.buffer_usage & !0x4 == 0x201f1,
            3 => n.buffer_usage == 0x20023,
            _ => return false,
        };
        a.valid()
            && a.kind == RESOURCE_BUFFER
            && a.shared_id > 0
            && a.shared_id <= i32::MAX as u32
            && a.logical_bytes == a.bytes
            && a.image_format == 0
            && a.levels == 0
            && a.layers == 0
            && a.primary_format == 0
            && a.refresh_numerator == 0
            && a.refresh_denominator == 0
            && n.magic == NATIVE_BUFFER_SHARE_MAGIC
            && ((n.version == NATIVE_BUFFER_SHARE_VERSION && n.reserved == 0)
                || (n.version == NATIVE_BUFFER_SHARE_REUSABLE_VERSION
                    && n.reserved == NATIVE_BUFFER_MEMORY_REUSABLE
                    && n.width == 0
                    && n.buffer_kind == 1))
            && n.allocation_size == a.bytes
            && n.heap_bytes > 0
            && n.heap_bytes <= n.allocation_size
            && n.heap_bytes % NATIVE_HEAP_ALIGNMENT == 0
            && (matches!(n.alignment, 0 | NATIVE_HEAP_ALIGNMENT)
                || (n.width == 0
                    && matches!(n.heap_flags, 0x20 | 2 | 0x22)
                    && n.alignment == 4 << 20))
            && n.width <= n.heap_bytes
            && (n.width == 0
                || n.width.div_ceil(NATIVE_HEAP_ALIGNMENT) * NATIVE_HEAP_ALIGNMENT <= n.heap_bytes)
            && (n.heap_flags == 4
                || (n.width == 0
                    && matches!(n.heap_flags, 0x20 | 2 | 0x22)
                    && matches!(n.memory_pool, 0 | 1)
                    && n.cpu_page == 0
                    && n.buffer_kind == 1))
            && n.creation_node <= 1
            && n.visible_node <= 1
            && n.resource_flags & !0x10 == 0
            && (n.width != 0 || n.resource_flags == 0)
            && n.memory_type_index < 32
            && matches!(
                (n.memory_pool, n.cpu_page, n.buffer_kind),
                (0 | 1, 0, 1) | (0, 1, 2) | (0, 2, 2 | 3)
            )
            && (buffer_usage_valid
                || (n.width == 0
                    && matches!(n.heap_flags, 0x20 | 2 | 0x22)
                    && n.buffer_kind == 1
                    && n.buffer_usage == 3))
    }

    pub fn matches(&self, other: &Self) -> bool {
        self.valid() && other.valid() && self == other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn descriptor() -> NativeBufferAllocationDesc {
        NativeBufferAllocationDesc {
            allocation: AllocationDesc {
                magic: PRIVATE_MAGIC,
                version: PRIVATE_VERSION,
                bytes: 65536,
                width: 0,
                height: 0,
                kind: RESOURCE_BUFFER,
                shared_id: 73,
                logical_bytes: 65536,
                pitch: 0,
                format: 0,
                image_format: 0,
                levels: 0,
                layers: 0,
                primary_format: 0,
                refresh_numerator: 0,
                refresh_denominator: 0,
                reserved: 0,
            },
            native: NativeBufferShare {
                magic: NATIVE_BUFFER_SHARE_MAGIC,
                version: NATIVE_BUFFER_SHARE_VERSION,
                heap_bytes: 65536,
                width: 257,
                allocation_size: 65536,
                memory_pool: 1,
                heap_flags: 4,
                buffer_kind: 1,
                memory_type_index: 0,
                buffer_usage: 0x201f3,
                ..NativeBufferShare::default()
            },
        }
    }

    #[test]
    fn standard_allocation_builder_checks_bounds_and_page_rounds() {
        let staging = AllocationDesc::standard(RESOURCE_RGBA8, 1280, 720, 0, 0, 0).unwrap();
        assert!(staging.valid());
        assert_eq!(staging.pitch, 1280 * 4);
        assert_eq!(staging.logical_bytes, 1280 * 720 * 4);
        assert_eq!(staging.bytes % PAGE_BYTES, 0);

        let primary =
            AllocationDesc::standard(RESOURCE_SHARED_PRIMARY, 1920, 1080, 21, 60, 1).unwrap();
        assert!(primary.valid());
        assert_eq!(primary.primary_format, 21);
        assert_eq!(primary.refresh_numerator, 60);

        assert!(AllocationDesc::standard(RESOURCE_RGBA8, 0, 720, 0, 0, 0).is_none());
        assert!(
            AllocationDesc::standard(RESOURCE_RGBA8, MAX_DIMENSION + 1, 1, 0, 0, 0).is_none()
        );
        assert!(AllocationDesc::standard(RESOURCE_BUFFER, 64, 64, 0, 0, 0).is_none());
    }

    #[test]
    fn native_buffer_sharing_invariants_preserved() {
        let old = descriptor();
        assert!(old.valid());
        let mut d = old;
        d.native.version = NATIVE_BUFFER_SHARE_REUSABLE_VERSION;
        d.native.reserved = NATIVE_BUFFER_MEMORY_REUSABLE;
        d.native.width = 0;
        assert!(d.valid() && d.matches(&d) && !old.matches(&d));
        for flags in [0, 2, 3, u32::MAX] {
            let mut bad = d;
            bad.native.reserved = flags;
            assert!(!bad.valid());
        }
    }
}
