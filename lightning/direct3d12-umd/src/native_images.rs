//! Module: lightning.direct3d12_umd.native_images
//! Purpose: Own the bounded committed native color image and initialization lifetime.
//! Created: 2026-10-24
//! Architecture: C snapshots genuine R0 heap/resource descriptors. Rust owns
//! shape admission, exact native keys, hidden rollback and publication. Selected
//! Vulkan images stay owned before any GPU clear; padding and public caps are
//! outside this experimental, opaque-layout, single-extent contract.
#[path="native_sparse_images.rs"]
pub mod sparse_images;
use crate::native_objects::{self, ExternalChildLease, PairedBacking, STORAGE_BYTES};
use crate::native_transfer::TransferResult;
use crate::resources;
use core::cell::UnsafeCell;

pub const BUNDLE_VERSION: u32 = 1;
pub const IMAGE_VERSION: u32 = 1;
// Tier1 needs128 independent SRVs per stage. Keep room for all graphics
// stages,compute and writable attachments without the old16-image ceiling.
pub const IMAGE_BACKING_CAPACITY:u32=1024;
pub const IMAGE_WIDTH: u32 = 64;
pub const IMAGE_HEIGHT: u32 = 64;
// This cap is also checked against the shared guest adapter contract by C.
pub use lightning_contracts::adapter as image_adapter_contract;
pub const IMAGE_DIMENSION_LIMIT: u32 = image_adapter_contract::MAXIMUM_DIMENSION;

pub fn supported_extent(width: u32, height: u32) -> bool {
    (1..=IMAGE_DIMENSION_LIMIT).contains(&width) && (1..=IMAGE_DIMENSION_LIMIT).contains(&height)
}
pub const IMAGE_FORMAT_D32: u32 = 40;
pub const IMAGE_FORMAT_D16: u32 = 55;
pub const IMAGE_FORMAT_D24S8: u32 = 45;
pub const IMAGE_FORMAT_D32S8: u32 = 20;
pub fn supported_stencil_format(format: u32) -> bool {
    matches!(format, 19 | 44 | IMAGE_FORMAT_D24S8 | IMAGE_FORMAT_D32S8)
}

pub fn supported_depth_format(format: u32) -> bool {
    matches!(
        format,
        IMAGE_FORMAT_D32 | IMAGE_FORMAT_D16 | IMAGE_FORMAT_D24S8 | IMAGE_FORMAT_D32S8
    )
}

pub fn depth_resource_format(format:u32)->bool {matches!(format,19|39|44|53) || supported_depth_format(format)}
/// R32/R16 typeless formats are color resources unless their declared role is depth.
pub fn depth_resource_role(format:u32,flags:u32)->bool{
 depth_resource_format(format) && (!matches!(format,39|53) || flags&IMAGE_RESOURCE_DEPTH_STENCIL!=0)
}
pub fn resource_plane_count(format:u32)->u32{if supported_stencil_format(format){2}else{1}}
/// D3D12 orders subresources by mip, array layer, then plane.
pub fn image_subresource_parts(format:u32,mips:u32,layers:u32,index:u64)->Option<(u32,u32,u32)>{
    let per_plane=u64::from(mips)*u64::from(layers);
    if per_plane==0 || index>=per_plane*u64::from(resource_plane_count(format)){return None;}
    Some(((index%u64::from(mips))as u32,((index%per_plane)/u64::from(mips))as u32,(index/per_plane)as u32))
}
pub fn stencil_sampled_format(format:u32)->bool{matches!(format,22|47)}
pub fn sampled_view_plane(format:u32)->u32{u32::from(stencil_sampled_format(format))}
pub fn sampled_view_format(resource:u32,view:u32)->bool {
    if formats::block_typeless(view){return false;}
    formats::color_view_compatible(resource,view) || (resource==view && formats::block_format(view).is_some()) || matches!((resource,view),(39,41)|(19,21)|(19,22)|(44,46)|(44,47)|(53,56)) ||
        (formats::block_typeless(resource) && formats::block_format(view).is_some_and(|entry|entry.group==resource))
}
pub fn footprint_format(resource:u32,footprint:u32)->bool {
    resource==footprint || formats::color_view_compatible(resource,footprint) || formats::color_view_compatible(footprint,resource) || match (formats::block_resource_format(resource),formats::block_resource_format(footprint)) {
        (Some(a),Some(b))=>a.group==b.group,_=>false,
    }
}
/// Depth/stencil buffer footprints use the selected plane's R32/R16/R8 family.
pub fn plane_footprint_format(resource:u32,plane:u32,footprint:u32)->bool {
    if !depth_resource_format(resource){return plane==0 && footprint_format(resource,footprint);}
    match (resource,plane) {
        (19|20|44|45,1)=>(60..=64).contains(&footprint),
        (53|55,0)=>(53..=59).contains(&footprint),
        (19|20|39|40|44|45,0)=>(39..=43).contains(&footprint),
        _=>false,
    }
}
pub fn attachment_view_format(resource:u32,view:u32)->bool {formats::color_view_compatible(resource,view) || (resource==view && supported_depth_format(view)) || matches!((resource,view),(39,40)|(19,20)|(44,45)|(53,55))}
pub fn supported_attachment_format(format: u32) -> bool {
    render_target_color_format(format) || depth_resource_format(format)
}

pub fn attachment_state(format: u32) -> u32 {
    if depth_resource_format(format) {
        IMAGE_STATE_DEPTH_WRITE
    } else {
        IMAGE_STATE_RENDER_TARGET
    }
}

pub const IMAGE_FORMAT_RGBA16_FLOAT: u32 = 10;
pub const IMAGE_FORMAT_RGBA16_UNORM: u32 = 11;
pub const IMAGE_FORMAT_RGB10A2: u32 = 24;
pub const IMAGE_FORMAT_R8_UNORM: u32 = 61;
pub const IMAGE_FORMAT_RG8_UNORM: u32 = 49;
pub const IMAGE_FORMAT_R16_UNORM: u32 = 56;
pub const IMAGE_FORMAT_RG16_UNORM: u32 = 35;
pub const IMAGE_FORMAT_RGBA8: u32 = 28;
pub const IMAGE_FORMAT_BGRA8: u32 = 87;

#[path = "native_formats.rs"]
pub mod formats;
pub fn color_texel_bytes(format: u32) -> Option<u32> {
    formats::color_resource_format(format).map(|entry| entry.bytes)
}
pub fn sampled_scalar_type(format: u32) -> u16 {
    if stencil_sampled_format(format){1}else{formats::texture_color_format(format).map_or(3, |entry| entry.scalar)}
}
/// RGB32 resources may resolve as FLOAT through matching typed/typeless
/// storage. UINT/SINT RGB32 resolves are not part of the D3D contract.
pub fn resolve_formats_compatible(source:u32,destination:u32,format:Option<u32>)->bool{
 if formats::rgb32(source)||formats::rgb32(destination){return matches!(source,5|6)&&matches!(destination,5|6)&&match format{Some(f)=>f==6,None=>source==6&&destination==6};}
 supported_color_format(source)&&source==destination&&format.is_none_or(|f|f==source)
}
pub fn copy_resource_format_compatible(source:u32,destination:u32)->bool {
    if (matches!(source,39..=43)&&matches!(destination,39..=43)) || (matches!(source,53..=59)&&matches!(destination,53..=59)){return true;}
    if depth_resource_format(source)||depth_resource_format(destination) {
        return (depth_resource_format(source)&&source==destination)||matches!((source,destination),(39,40)|(40,39)|(19,20)|(20,19)|(44,45)|(45,44)|(53,55)|(55,53));
    }
    copy_color_format_compatible(source,destination)
}
pub fn copy_color_format_compatible(source: u32, destination: u32) -> bool {
    match (
        formats::color_resource_format(source),
        formats::color_resource_format(destination),
    ) {
        (Some(a), Some(b)) => a.group == b.group,
        _ => match (formats::block_resource_format(source),formats::block_resource_format(destination)) {
            (Some(a),Some(b))=>a.group==b.group,
            _=>false,
        },
    }
}
pub fn supported_sampled_shader_shape(shape:u16)->bool {
    matches!(shape>>8,1..=3) && matches!(shape&191,1|2|3|4|0x11|0x12|0x14|0x22|0x32)
}
pub fn render_target_color_format(format:u32)->bool {format!=67 && formats::color_format(format).is_some()}
pub fn supported_color_format(format: u32) -> bool {
    color_texel_bytes(format).is_some() || formats::block_resource_format(format).is_some()
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_color_texel_bytes(format: u32) -> u32 {
    color_texel_bytes(format).unwrap_or(0)
}
pub const IMAGE_USAGE_RENDER_TARGET_TRANSFER: u32 = 1;
pub const IMAGE_USAGE_DEPTH_TRANSFER: u32 = 2;
pub const IMAGE_USAGE_SAMPLED_TRANSFER:u32=3;
pub const IMAGE_ARRAY_LAYER_LIMIT: u32 = 2048;
pub fn supported_mip_levels(resource:u32,width:u32,height:u32,depth:u32,samples:u32,mips:u32)->bool {
    let largest=width.max(height).max(if resource==IMAGE_RESOURCE_TEXTURE3D{depth}else{1});
    mips!=0 && mips<=u32::BITS-largest.leading_zeros() && (samples==1 || mips==1)
}
pub const STANDARD_SAMPLE_QUALITY:u32=u32::MAX;
pub fn supported_sample_quality(samples:u32,quality:u32)->bool {
    quality==0 || (samples>1 && quality==STANDARD_SAMPLE_QUALITY)
}
unsafe extern "C" {
    fn ql_dx12_native_allocation_pending_locked(device:usize,cookie:u64,allocation:u32,queued:u8)->u8;fn ql_dx12_native_standard_sample_locations(adapter:usize)->u32;}
pub fn selected_sample_quality(adapter:usize,samples:u32,quality:u32)->bool {
    supported_sample_quality(samples,quality) && (quality==0 || unsafe{ql_dx12_native_standard_sample_locations(adapter)}!=0)
}
pub fn supported_sample_count(samples: u32) -> bool {
    matches!(samples, 1 | 2 | 4 | 8 | 16)
}
pub const IMAGE_RESOURCE_TEXTURE1D: u32 = 2;
pub const IMAGE_RESOURCE_TEXTURE2D: u32 = 3;
pub const IMAGE_RESOURCE_TEXTURE3D: u32 = 4;
pub const IMAGE_VOLUME_DIMENSION_LIMIT: u32 = 2048;

fn supported_image_extent(resource_type: u32, width: u32, height: u32) -> bool {
    let supported_type = match resource_type {
        IMAGE_RESOURCE_TEXTURE1D => height == 1,
        IMAGE_RESOURCE_TEXTURE2D => true,
        IMAGE_RESOURCE_TEXTURE3D => {
            width <= IMAGE_VOLUME_DIMENSION_LIMIT && height <= IMAGE_VOLUME_DIMENSION_LIMIT
        }
        _ => false,
    };
    supported_type && supported_extent(width, height)
}
pub const IMAGE_RESOURCE_RENDER_TARGET: u32 = 1;
pub const IMAGE_RESOURCE_DEPTH_STENCIL: u32 = 2;
pub const IMAGE_STATE_RENDER_TARGET: u32 = 4;
pub const IMAGE_RESOURCE_SIMULTANEOUS_ACCESS:u32=8;
pub const IMAGE_STATE_UNORDERED_ACCESS:u32=8;
pub const IMAGE_STATE_SHADER_RESOURCE:u32=0xc0;
pub const IMAGE_STATE_DEPTH_WRITE: u32 = 16;
pub const IMAGE_STATE_DEPTH_READ:u32=32;
pub fn read_state_supported(depth:bool,flags:u32,state:u32)->bool{
    let mask=IMAGE_STATE_SHADER_RESOURCE|0x800|if depth && flags&IMAGE_RESOURCE_DEPTH_STENCIL!=0{IMAGE_STATE_DEPTH_READ}else{0};
    state!=0 && state&!mask==0 && (state&IMAGE_STATE_SHADER_RESOURCE==0 || flags&0x10!=0)
}
pub const IMAGE_LAYOUT_UNDEFINED: u32 = 0;
pub const IMAGE_LAYOUT_ROW_MAJOR: u32 = 1;
pub const IMAGE_LAYOUT_OPAQUE: u32 = 0x100;
pub const IMAGE_MEMORY_L0: u32 = 0;
pub const IMAGE_MEMORY_L1: u32 = 1;
pub const IMAGE_CPU_NOT_AVAILABLE: u32 = 0;
pub const IMAGE_HEAP_PRIMARY:u32=0x10;
pub const IMAGE_HEAP_RT_DS: u32 = 0x20;
pub const IMAGE_NODE_MASK: u32 = 1;
pub const IMAGE_HEAP_ALIGNMENT: u64 = 64 << 10;
pub const IMAGE_MSAA_HEAP_ALIGNMENT:u64=4<<20;
/// The runtime validates small-MSAA eligibility before requesting64K. A zero
/// restriction selects the ordinary placement alignment for this resource.
pub fn allocation_alignment(samples:u32,restriction:u64)->Option<u64>{
    match restriction {
        0=>Some(if samples>1{IMAGE_MSAA_HEAP_ALIGNMENT}else{IMAGE_HEAP_ALIGNMENT}),
        IMAGE_HEAP_ALIGNMENT=>Some(IMAGE_HEAP_ALIGNMENT),
        IMAGE_MSAA_HEAP_ALIGNMENT if samples>1=>Some(IMAGE_MSAA_HEAP_ALIGNMENT),
        _=>None,
    }
}
pub const IMAGE_MAX_ALLOCATION_BYTES: u64 = resources::NATIVE_MAX_ALLOCATION_BYTES;
const PAIR_CAPACITY: usize = IMAGE_BACKING_CAPACITY as usize;
const MEMORY_TYPE_COUNT: u32 = u32::BITS;
const INVALID: i32 = 0x8007_0057u32 as i32;
const NO_MEMORY: i32 = 0x8007_000Eu32 as i32;
const FAIL: i32 = 0x8000_4005u32 as i32;
const BUSY: i32 = 0x887A_000Au32 as i32;

macro_rules! record {
    ($name:ident, $visit:ident, $($field:ident:$kind:ident),* $(,)?) => {
        #[repr(C)]
        #[derive(Clone, Copy, Default)]
        pub struct $name {
            $(pub $field: $kind,)*
        }
        pub fn $visit(mut field: impl FnMut(&str, &str, usize)) {
            $(field(stringify!($field), stringify!($kind),
                core::mem::offset_of!($name, $field));)*
        }
    };
}

record!(ImageRequest, visit_request,
    version: u32, size: u32, width: u32, height: u32, format: u32,
    usage: u32, node_mask: u32, resource_type: u32, array_layers: u32, depth: u32, sample_count: u32, linear_layout: u32);
// Immutable dedicated-image import facts, separate from the private image ABI.
record!(ImageSharedAllocation,visit_shared_allocation,
    allocation_size:u64,linear_offset:u64,row_pitch:u64,depth_pitch:u64,array_pitch:u64,
    version:u32,size:u32,width:u32,height:u32,format:u32,usage:u32,node_mask:u32,
    resource_type:u32,array_layers:u32,depth:u32,sample_count:u32,linear_layout:u32,
    mip_levels:u32,memory_type_index:u32,vk_format:u32,vk_flags:u32,vk_usage:u32,reserved:u32);
impl ImageSharedAllocation {
    pub fn request(&self)->ImageRequest {ImageRequest {
        version:IMAGE_VERSION,size:core::mem::size_of::<ImageRequest>()as u32,
        width:self.width,height:self.height,format:self.format,usage:self.usage,
        node_mask:self.node_mask,resource_type:self.resource_type,array_layers:self.array_layers,
        depth:self.depth,sample_count:self.sample_count,linear_layout:self.linear_layout,
    }}
    pub fn supported(&self)->bool {
        self.version==IMAGE_VERSION && self.size as usize==core::mem::size_of::<Self>() &&
        self.allocation_size!=0 && self.allocation_size<=IMAGE_MAX_ALLOCATION_BYTES &&
        self.memory_type_index<32 && self.vk_format!=0 && self.vk_usage!=0 && self.reserved==0 &&
        self.request().supported() && supported_mip_levels(self.resource_type,self.width,self.height,self.depth,self.sample_count,self.mip_levels) &&
        (self.linear_layout!=0 || [self.linear_offset,self.row_pitch,self.depth_pitch,self.array_pitch]==[0;4])
    }
}
record!(ImageRequirements, visit_backend_requirements,
    version: u32, size: u32, allocation_size: u64, alignment: u64,
    memory_type_bits: u32, memory_type_index: u32, properties: u32, reserved: u32, linear_offset: u64, row_pitch: u64, depth_pitch: u64, array_pitch: u64);
record!(ImageResult, visit_result,
    version: u32, size: u32, token: u64, allocation_size: u64, alignment: u64,
    properties: u32, reserved: u32, linear_offset: u64, row_pitch: u64, depth_pitch: u64, array_pitch: u64);
record!(ImageShape, visit_shape,
    width: u64, resource_type: u32, height: u32, depth_or_array: u32, mip_levels: u32,
    format: u32, sample_count: u32, sample_quality: u32, layout: u32,
    resource_flags: u32, initial_state: u32, row_layout: u32, reuse: u32, reserved: u32, linear_layout: u32);
record!(HeapShape, visit_heap,
    byte_size: u64, alignment: u64, memory_pool: u32, cpu_page: u32,
    heap_flags: u32, creation_node: u32, visible_node: u32, reserved: u32);
record!(NativeRequirements, visit_requirements,
    resource_data_size: u64, resource_data_alignment: u64, layout: u32, reserved: u32);
record!(Created, visit_created, heap_cookie: u64, resource_cookie: u64);
record!(ImageInfo, visit_info,
    version: u32, bytes: u32, width: u32, height: u32, format: u32, layout: u32,
    heap_bytes: u64, allocation_bytes: u64, initial_state: u32, reserved: u32);

fn block_shape(format:u32,resource:u32,width:u32,height:u32,samples:u32,linear:u32)->bool {
    if formats::rgb32(format) && linear!=0{return false;}
    if formats::packed_rgb(format) && (width%2!=0 || samples!=1 || linear!=0){return false;}
    formats::block_resource_format(format).is_none() || (resource!=IMAGE_RESOURCE_TEXTURE1D && width%4==0 && height%4==0 && samples==1 && linear==0)
}

impl ImageRequest {
    pub fn supported(&self) -> bool {
        (self.format!=67 || self.sample_count==1) && block_shape(self.format,self.resource_type,self.width,self.height,self.sample_count,self.linear_layout) && self.linear_layout <= 1
            && self.version == IMAGE_VERSION
            && self.size as usize == core::mem::size_of::<Self>()
            && supported_image_extent(self.resource_type, self.width, self.height)
            && (supported_color_format(self.format)||depth_resource_format(self.format))
            && (self.usage!=IMAGE_USAGE_DEPTH_TRANSFER
                || self.resource_type != IMAGE_RESOURCE_TEXTURE3D)
            && (1..=IMAGE_ARRAY_LAYER_LIMIT).contains(&self.array_layers)
            && (if self.resource_type == IMAGE_RESOURCE_TEXTURE3D {
                self.array_layers == 1 && (1..=IMAGE_VOLUME_DIMENSION_LIMIT).contains(&self.depth)
            } else {
                self.depth == 1
            })
            && supported_sample_count(self.sample_count)
            && (self.sample_count == 1 || self.resource_type == IMAGE_RESOURCE_TEXTURE2D)
            && if matches!(self.format,39|53){matches!(self.usage,IMAGE_USAGE_DEPTH_TRANSFER|IMAGE_USAGE_RENDER_TARGET_TRANSFER)}else{self.usage==if depth_resource_format(self.format){IMAGE_USAGE_DEPTH_TRANSFER}else if self.format==67 || formats::packed_rgb(self.format) || formats::block_resource_format(self.format).is_some(){IMAGE_USAGE_SAMPLED_TRANSFER}else{IMAGE_USAGE_RENDER_TARGET_TRANSFER}}
            && self.node_mask == IMAGE_NODE_MASK
    }
}

impl ImageShape {
    pub fn is_depth(&self)->bool{depth_resource_role(self.format,self.resource_flags)}
    pub fn primary_shape(&self)->bool {
        self.resource_type==IMAGE_RESOURCE_TEXTURE2D && self.depth_or_array==1 && self.mip_levels==1 && self.sample_count==1 && self.sample_quality==0 && matches!(self.format,28|29|87|91) && self.row_layout==0
    }
    fn resource_state_supported(&self)->bool {
        if (self.format==67 || formats::packed_rgb(self.format) || formats::block_resource_format(self.format).is_some()) && (self.resource_flags&!0x18!=0 || self.sample_count!=1 || matches!(self.initial_state,4|8|0x1000|0x2000)){return false;}
        if formats::rgb32(self.format) && self.resource_flags&!0x18!=0{return false;}
        let roles=self.resource_flags & !0x18;
        if self.resource_flags & !0x1b!=0 || (self.resource_flags&IMAGE_RESOURCE_SIMULTANEOUS_ACCESS!=0 && (self.is_depth() || self.sample_count!=1)) || if self.is_depth(){roles!=IMAGE_RESOURCE_DEPTH_STENCIL}else{!matches!(roles,0|IMAGE_RESOURCE_RENDER_TARGET)}{return false;}
        let read=read_state_supported(self.is_depth(),self.resource_flags,self.initial_state);
        matches!(self.initial_state,0|0x400|0x800) || (!self.is_depth() && ((self.initial_state==0x2000 && self.sample_count>1)||(self.initial_state==0x1000 && self.sample_count==1))) || read || (self.initial_state==IMAGE_STATE_UNORDERED_ACCESS && !self.is_depth() && formats::image_storage_format(self.format) && self.sample_count==1) || (self.initial_state==(if self.is_depth(){IMAGE_STATE_DEPTH_WRITE}else{IMAGE_STATE_RENDER_TARGET}) && roles!=0)
    }
    pub(crate) fn supported(&self, layout: u32) -> bool {
        self.linear_layout <= 1
            && block_shape(self.format,self.resource_type,self.width as u32,self.height,self.sample_count,self.linear_layout)
            && self.width <= u64::from(IMAGE_DIMENSION_LIMIT)
            && supported_image_extent(self.resource_type, self.width as u32, self.height)
            && (1..=if self.resource_type == IMAGE_RESOURCE_TEXTURE3D {
                IMAGE_VOLUME_DIMENSION_LIMIT
            } else {
                IMAGE_ARRAY_LAYER_LIMIT
            })
                .contains(&self.depth_or_array)
            && supported_mip_levels(self.resource_type,self.width as u32,self.height,if self.resource_type==IMAGE_RESOURCE_TEXTURE3D{self.depth_or_array}else{1},self.sample_count,self.mip_levels)
            && (supported_color_format(self.format)||self.is_depth())
            && (!self.is_depth()
                || self.resource_type != IMAGE_RESOURCE_TEXTURE3D)
            && supported_sample_count(self.sample_count)
            && (self.sample_count == 1 || self.resource_type == IMAGE_RESOURCE_TEXTURE2D)
            && supported_sample_quality(self.sample_count,self.sample_quality)
            && (self.layout == layout || (layout == IMAGE_LAYOUT_OPAQUE
                && self.layout == IMAGE_LAYOUT_ROW_MAJOR && self.linear_layout == 1))
            && self.resource_state_supported()
            && self.row_layout == 0
            && self.reuse == 0
            && self.reserved == 0
    }

    pub(crate) fn request(&self) -> ImageRequest {
        ImageRequest {
            version: IMAGE_VERSION,
            size: core::mem::size_of::<ImageRequest>() as u32,
            width: self.width as u32,
            height: self.height,
            format: self.format,
            usage: if self.is_depth(){IMAGE_USAGE_DEPTH_TRANSFER}else if self.format==67 || formats::packed_rgb(self.format) || formats::block_resource_format(self.format).is_some(){IMAGE_USAGE_SAMPLED_TRANSFER}else{IMAGE_USAGE_RENDER_TARGET_TRANSFER},
            node_mask: IMAGE_NODE_MASK,
            resource_type: self.resource_type,
            sample_count: self.sample_count,
            linear_layout: self.linear_layout,
            array_layers: if self.resource_type == IMAGE_RESOURCE_TEXTURE3D {
                1
            } else {
                self.depth_or_array
            },
            depth: if self.resource_type == IMAGE_RESOURCE_TEXTURE3D {
                self.depth_or_array
            } else {
                1
            },
        }
    }
}

impl HeapShape {
    fn resource_alignment(&self,shape:&ImageShape)->u64 {
        allocation_alignment(shape.sample_count,if self.alignment==IMAGE_HEAP_ALIGNMENT{IMAGE_HEAP_ALIGNMENT}else{0}).expect("supported heap/resource")
    }
    pub(crate) fn accepts(&self,shape:&ImageShape)->bool{
        if self.byte_size != u64::MAX && self.byte_size%self.alignment.max(self.resource_alignment(shape))!=0{return false;}
        let class=self.heap_flags&!IMAGE_HEAP_PRIMARY;
        (self.heap_flags&IMAGE_HEAP_PRIMARY==0 || shape.primary_shape()&&shape.linear_layout==1) &&
            (class==0 || class==0x22 || if shape.resource_flags&3!=0{class==IMAGE_HEAP_RT_DS}else{class==2})
    }
    pub(crate) fn supported(&self) -> bool {
        (self.byte_size == u64::MAX || (self.byte_size != 0 && self.byte_size <= IMAGE_MAX_ALLOCATION_BYTES))
            && matches!(self.alignment, 0 | IMAGE_HEAP_ALIGNMENT | IMAGE_MSAA_HEAP_ALIGNMENT)
            && matches!(self.memory_pool,IMAGE_MEMORY_L0|IMAGE_MEMORY_L1)
            && (self.heap_flags&IMAGE_HEAP_PRIMARY==0 || self.memory_pool==IMAGE_MEMORY_L1)
            && self.cpu_page == IMAGE_CPU_NOT_AVAILABLE
            && matches!(self.heap_flags,0|2|0x22|IMAGE_HEAP_PRIMARY|0x12|IMAGE_HEAP_RT_DS|0x30|0x32)
            && self.creation_node <= IMAGE_NODE_MASK
            && self.visible_node <= IMAGE_NODE_MASK
            && self.reserved == 0
    }
}

/// A fixed extent makes the queried real requirements deterministic without
/// claiming a cross-dimension Vulkan memory-size monotonicity guarantee. Only
/// an actual compatible image requirement may determine this native heap size.
fn memory_properties_for_pool(pool:u32)->u32{
    if pool==IMAGE_MEMORY_L0{resources::HOST_VISIBLE|resources::HOST_COHERENT}else{resources::DEVICE_LOCAL}
}
fn native_requirements_in_pool(raw:ImageRequirements,alignment:u64,pool:u32)->Result<NativeRequirements,i32>{
    let properties=memory_properties_for_pool(pool);
    if raw.version != IMAGE_VERSION
        || raw.size as usize != core::mem::size_of::<ImageRequirements>()
        || raw.allocation_size == 0
        || raw.allocation_size > IMAGE_MAX_ALLOCATION_BYTES
        || !raw.alignment.is_power_of_two()
        || raw.alignment > alignment
        || alignment % raw.alignment != 0
        || raw.memory_type_index >= MEMORY_TYPE_COUNT
        || raw.memory_type_bits & (1u32 << raw.memory_type_index) == 0
        || raw.properties & properties != properties
        || raw.reserved != 0
    {
        return Err(FAIL);
    }
    let rounded = raw
        .allocation_size
        .checked_add(alignment - 1)
        .ok_or(FAIL)?
        & !(alignment - 1);

    if rounded > IMAGE_MAX_ALLOCATION_BYTES {
        return Err(FAIL);
    }
    Ok(NativeRequirements {
        resource_data_size: rounded,
        resource_data_alignment: alignment,
        layout: IMAGE_LAYOUT_OPAQUE,
        reserved: 0,
    })
}

unsafe extern "C" {
    fn ql_dx12_native_recording_allocate(bytes:usize)->*mut core::ffi::c_void;
    fn ql_dx12_native_recording_free(memory:*mut core::ffi::c_void);
    fn ql_dx12_native_parent_fault(parent: usize, status: i32) -> i32;
    fn ql_dx12_policy_lock();
    fn ql_dx12_policy_unlock();
    fn ql_dx12_native_parent_status(adapter: usize) -> i32;
    fn ql_dx12_native_image_query_mips_in_pool(
        adapter: usize,
        request: *const ImageRequest,
        mip_levels:u32,
        pool:u32,
        output: *mut ImageRequirements,
    ) -> i32;
    fn ql_dx12_native_image_create_mips_in_pool(
        adapter: usize,
        request: *const ImageRequest,
        mip_levels:u32,
        heap_bytes: u64,
        pool:u32,
        output: *mut ImageResult,
        shared_id: *mut u32,
    ) -> i32;
    fn ql_dx12_native_image_initialize(
        adapter: usize,
        token: u64,
        output: *mut TransferResult,
    ) -> i32;
    fn ql_dx12_native_image_initialize_drain(
        adapter: usize,
        token: u64,
        output: *mut TransferResult,
    ) -> i32;
    fn ql_dx12_wddm_bind_image(
        callbacks: *const native_objects::WddmResourceCallbacks,
        runtime_device: usize,
        shared_id: u32,
        bytes: u64,
        owner: *mut usize,
    ) -> i32;
    fn ql_dx12_native_image_shared_allocation(adapter:usize,token:u64,facts:*mut ImageSharedAllocation)->i32;
    fn ql_dx12_native_image_import_in_pool(adapter:usize,blob:u32,facts:*const ImageSharedAllocation,pool:u32,output:*mut ImageResult)->i32;
    fn ql_dx12_wddm_open_native_image(callbacks:*const native_objects::WddmResourceCallbacks,
        runtime:usize,runtime_resource:usize,kernel_resource:u32,allocation:u32,bytes:u64,output:*mut usize)->i32;
    fn ql_dx12_wddm_bind_native_image(callbacks:*const native_objects::WddmResourceCallbacks,
        runtime:usize,runtime_resource:usize,blob:u32,heap:*const HeapShape,shape:*const ImageShape,
        facts:*const ImageSharedAllocation,output:*mut usize)->i32;
    fn ql_dx12_wddm_unbind_image(owner: usize) -> i32;
    fn ql_dx12_wddm_image_allocation(owner: usize) -> u32;
    fn ql_dx12_native_image_destroy(adapter: usize, token: u64) -> i32;
}

fn query_backend_in_pool(adapter:usize,request:&ImageRequest,mip_levels:u32,
    alignment_restriction:u64,pool:u32)->Result<(ImageRequirements,NativeRequirements),i32>{
    let alignment=allocation_alignment(request.sample_count,alignment_restriction).ok_or(INVALID)?;
    let mut raw = ImageRequirements::default();
    let status = unsafe { ql_dx12_native_image_query_mips_in_pool(adapter, request,mip_levels,pool, &mut raw) };

    if status < 0 {
        return Err(status);
    }
    Ok((raw,native_requirements_in_pool(raw,alignment,pool)?))
}

fn query_device(
    device: usize,
    cookie: u64,
    request: &ImageRequest,
    mip_levels:u32,
    sample_quality:u32,
    alignment_restriction:u64,
) -> Result<NativeRequirements, i32> {
    let lease = native_objects::retain_device_query(device, cookie)?;
    let queried = if selected_sample_quality(lease.adapter(),request.sample_count,sample_quality){query_backend_in_pool(lease.adapter(), request,mip_levels,alignment_restriction,IMAGE_MEMORY_L1)}else{Err(0x8000_4002u32 as i32)};
    let status = unsafe { ql_dx12_native_parent_status(lease.adapter()) };
    let admitted = if status < 0 {
        Err(status)
    } else {
        native_objects::with_device_admission(device, cookie, || queried.map(|(_, native)| native))
    };
    native_objects::release_device_query(lease);
    admitted
}

/// C owns valid aligned normalized snapshots and a distinct writable output for
/// this call. It guards the complete genuine output range against native keys
/// and input aliases; Rust publishes only a fully successful local result.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_image_requirements(
    device: usize,
    cookie: u64,
    shape: *const ImageShape,
    alignment_restriction: u64,
    visible_node: u32,
    output: *mut NativeRequirements,
) -> i32 {
    if shape.is_null()
        || output.is_null()
        || visible_node > IMAGE_NODE_MASK
    {
        return INVALID;
    }
    let shape = unsafe { shape.read() };

    if shape.layout==2{
        if !matches!(alignment_restriction,0|IMAGE_HEAP_ALIGNMENT){return INVALID;}
        return match sparse_images::query(device,cookie,&shape){Ok(f)=>{unsafe{output.write(NativeRequirements{resource_data_size:f[3]*IMAGE_HEAP_ALIGNMENT,resource_data_alignment:IMAGE_HEAP_ALIGNMENT,layout:2,reserved:0});}0},Err(e)=>e};
    }
    if !shape.supported(IMAGE_LAYOUT_UNDEFINED) {
        return INVALID;
    }
    match query_device(device, cookie, &shape.request(),shape.mip_levels,shape.sample_quality,alignment_restriction) {
        Ok(result) => {
            unsafe { output.write(result) };
            0
        }
        Err(status) => status,
    }
}

/// Private runtime storage is one cookie per heap/resource. A size query checks
/// real selected-device requirements without allocating memory or submitting GPU
/// initialization. Creation consumes the already resolved opaque layout only.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_image_size(
    device: usize,
    cookie: u64,
    heap: *const HeapShape,
    shape: *const ImageShape,
) -> usize {
    if heap.is_null() || shape.is_null() {
        return 0;
    }
    let heap = unsafe { heap.read() };
    let shape = unsafe { shape.read() };

    if !heap.supported() || !heap.accepts(&shape) || !shape.supported(IMAGE_LAYOUT_OPAQUE) {
        return 0;
    }
    match query_device(device, cookie, &shape.request(),shape.mip_levels,shape.sample_quality,heap.resource_alignment(&shape)) {
        Ok(requirements) if heap.byte_size >= requirements.resource_data_size => STORAGE_BYTES,
        _ => 0,
    }
}

fn image_reservation_callbacks(device:usize,cookie:u64)->Result<(usize,native_objects::WddmResourceCallbacks),i32>{
    match native_objects::wddm_resource_callbacks(device,cookie)?{
        Some((r,c)) if c.reserve_gpuva!=0 && c.free_gpuva!=0=>Ok((r,c)),
        _=>Err(0x8000_4002u32 as i32),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_images_reserved_size(device:usize,cookie:u64,shape:*const ImageShape)->usize{
    if shape.is_null() || image_reservation_callbacks(device,cookie).is_err(){return 0;}
    let shape=unsafe{shape.read()};
    if shape.layout==2{return if sparse_images::query(device,cookie,&shape).is_ok(){STORAGE_BYTES}else{0};}
    if !shape.supported(IMAGE_LAYOUT_OPAQUE){return 0;}
    if query_device(device,cookie,&shape.request(),shape.mip_levels,shape.sample_quality,0).is_ok(){STORAGE_BYTES}else{0}
}

unsafe extern "C" {fn ql_dx12_wddm_reserve_resource(callbacks:*const native_objects::WddmResourceCallbacks,runtime:usize,bytes:u64,output:*mut usize)->i32;}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_images_reserve(device:usize,cookie:u64,resource:usize,shape:*const ImageShape,output:*mut Created)->i32{
    if shape.is_null() || output.is_null(){return INVALID;}
    let shape=unsafe{shape.read()};if !(shape.supported(IMAGE_LAYOUT_OPAQUE)||(shape.layout==2&&sparse_images::query(device,cookie,&shape).is_ok())){return INVALID;}
    let (runtime,callbacks)=match image_reservation_callbacks(device,cookie){Ok(v)=>v,Err(status)=>return status};
    let count=shape.mip_levels*if shape.resource_type==IMAGE_RESOURCE_TEXTURE3D{1}else{shape.depth_or_array}*resource_plane_count(shape.format);
    let states=unsafe{ql_dx12_native_recording_allocate(count as usize*core::mem::size_of::<u32>())} as *mut u32;
    if states.is_null(){return NO_MEMORY;}
    for i in 0..count{unsafe{states.add(i as usize).write(shape.initial_state);}}
    let claim=match native_objects::claim_image_resource(device,cookie,resource){Ok(v)=>v,Err(status)=>{unsafe{ql_dx12_native_recording_free(states.cast());}return status;}};
    let index=with_registry(|r|{
        let index=r.iter().position(|p|p.state==State::Vacant)?;
        r[index]=Pair{state:State::Creating,device,device_cookie:cookie,resource,claim,reserved:true,
            resource_type:shape.resource_type,depth_or_array:shape.depth_or_array,sample_count:shape.sample_count,sample_quality:shape.sample_quality,
            mip_levels:shape.mip_levels,width:shape.width as u32,height:shape.height,format:shape.format,layout:shape.layout,
            resource_flags:shape.resource_flags,initial_state:shape.initial_state,logical_states:states as usize,logical_state_count:count,..Pair::vacant()};Some(index)
    });
    let Some(index)=index else{unsafe{ql_dx12_native_recording_free(states.cast());}release_claim(claim);return NO_MEMORY;};
    let result=(||{
        if !selected_sample_quality(claim.adapter,shape.sample_count,shape.sample_quality){return Err(0x8000_4002u32 as i32);}
        let bytes=if shape.layout==2{
            let(image,mapping)=sparse_images::create(claim.adapter,&shape)?;
            let bytes=unsafe{sparse_images::bytes(mapping)};
            with_registry(|r|{let p=&mut r[index];p.token=image.token;p.sparse=mapping;p.heap_bytes=bytes;p.resource_alignment=IMAGE_HEAP_ALIGNMENT;});bytes
        }else{
            let(raw,requirements)=query_backend_in_pool(claim.adapter,&shape.request(),shape.mip_levels,0,IMAGE_MEMORY_L1)?;
            with_registry(|r|{let p=&mut r[index];p.heap_bytes=requirements.resource_data_size;p.resource_alignment=requirements.resource_data_alignment;p.linear_offset=raw.linear_offset;p.row_pitch=raw.row_pitch;p.depth_pitch=raw.depth_pitch;p.array_pitch=raw.array_pitch;});requirements.resource_data_size
        };
        let mut owner=0;let status=unsafe{ql_dx12_wddm_reserve_resource(&callbacks,runtime,bytes,&mut owner)};
        with_registry(|r|r[index].wddm_owner=owner);if status<0{return Err(status);}
        let status=native_objects::ql_dx12_native_external_child_publish(claim.child);if status<0{return Err(status);}Ok(())
    })();
    if let Err(status)=result{
        if status==0x887a0005u32 as i32{let _=unsafe{ql_dx12_native_parent_fault(claim.adapter,status)};}
        let p=with_registry(|r|{let p=&mut r[index];p.state=State::Rollback;p.original_error=status;p.operating=true;*p});
        let _=cleanup(index,p);return status;
    }
    with_registry(|r|r[index].state=State::Live);
    unsafe{output.write(Created{heap_cookie:0,resource_cookie:claim.resource_cookie});}0
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Vacant,
    Creating,
    Live,
    Rollback,
    Retiring,
}
#[derive(Clone, Copy)]
struct Pair {
    state: State,
    operating: bool,
    offered: bool,
    device: usize,
    device_cookie: u64,
    heap: usize,
    resource: usize,
    claim: ExternalChildLease,
    token: u64,
    wddm_owner: usize,
    primary:bool,
    shared_id:u32,
    resource_type: u32,
    depth_or_array: u32,
    sample_count: u32,
    sample_quality:u32,
    mip_levels:u32,
    width: u32,
    height: u32,
    format: u32,
    layout: u32,
    resource_flags:u32,
    initial_state:u32,

    logical_states:usize,
    logical_state_count:u32,
    heap_bytes: u64,
    resource_alignment:u64,
    allocation_bytes: u64,
    linear_offset: u64,
    row_pitch: u64,
    depth_pitch: u64,
    array_pitch: u64,
    initialization_pending: bool,
    original_error: i32,
    references: u32,
    reserved:bool,
    recording_references:u32,
    mapping_references:u32,
    mapping_sequence:u64,
    pending_mapping:u64,
    placement_offset:u64,
    placement_parent:Option<crate::native_resources::ImageHeapLease>,
    pending_parent:Option<crate::native_resources::ImageHeapLease>,
    pending_token:u64,
    pending_initialization:bool,
    sparse:usize,
}
impl Pair {
    const fn vacant() -> Self {
        Self {
            state: State::Vacant,
            operating: false,
            offered: false,
            device: 0,
            device_cookie: 0,
            heap: 0,
            resource: 0,
            claim: ExternalChildLease {
                child: 0,
                adapter: 0,
                heap_cookie: 0,
                resource_cookie: 0,
            },
            token: 0,
            wddm_owner: 0,
            primary:false,
            shared_id:0,
            resource_type: 0,
            depth_or_array: 0,
            sample_count: 0,sample_quality:0,
            mip_levels:0,
            width: 0,
            height: 0,
            format: 0,
            layout: 0,
            resource_flags:0,initial_state:0,logical_states:0,logical_state_count:0,
            heap_bytes: 0,
            resource_alignment:0,
            allocation_bytes: 0,
            linear_offset: 0,
            row_pitch: 0,
            depth_pitch: 0,
            array_pitch: 0,
            initialization_pending: false,
            original_error: 0,
            references: 0,
            reserved:false,recording_references:0,mapping_references:0,mapping_sequence:0,pending_mapping:0,placement_offset:0,
            placement_parent:None,pending_parent:None,pending_token:0,pending_initialization:false,sparse:0,
        }
    }
}
struct Shared(UnsafeCell<[Pair; PAIR_CAPACITY]>);
// The common policy lock protects this registry and exact native heap leases.
// Locked heap-reference clones use that same lock; no backend,callback or nested
// locking occurs inside it. Operating pins each cleanup owner.
unsafe impl Sync for Shared {}
static REGISTRY: Shared = Shared(UnsafeCell::new([Pair::vacant(); PAIR_CAPACITY]));
fn with_registry<T>(operation: impl FnOnce(&mut [Pair; PAIR_CAPACITY]) -> T) -> T {
    unsafe {
        ql_dx12_policy_lock();
        let value = operation(&mut *REGISTRY.0.get());
        ql_dx12_policy_unlock();
        value
    }
}
fn release_claim(claim: ExternalChildLease) {
    assert_eq!(
        native_objects::ql_dx12_native_external_child_release(claim.child),
        0,
        "native image owns exact global heap/resource claim"
    );
}
fn receipt_valid(result: TransferResult) -> bool {
    result.attempted <= 1
        && result.accepted <= result.attempted
        && result.drain_complete <= 1
        && result.reserved == 0
        && (result.accepted == 0 || result.submitted != 0)
        && result.completed <= result.submitted
}
fn initialization_observed(status: i32, result: TransferResult) -> bool {
    status >= 0
        && receipt_valid(result)
        && result.attempted == 1
        && result.accepted == 1
        && result.drain_complete == 0
        && result.submitted != 0
        && result.completed == result.submitted
}
fn cleanup_error(pair: Pair, status: i32) -> i32 {
    if pair.original_error < 0 {
        pair.original_error
    } else {
        status
    }
}
fn cleanup(index: usize, pair: Pair) -> i32 {
    if pair.sparse!=0{let status=sparse_images::drain(pair);if status<0{with_registry(|r|r[index].operating=false);return cleanup_error(pair,status);}}
    if pair.initialization_pending {
        let mut result = TransferResult::default();
        let status = unsafe {
            ql_dx12_native_image_initialize_drain(pair.claim.adapter, pair.token, &mut result)
        };

        if !receipt_valid(result) || result.drain_complete != 1 {
            with_registry(|registry| registry[index].operating = false);
            return cleanup_error(pair, if status < 0 { status } else { BUSY });
        }
        with_registry(|registry| registry[index].initialization_pending = false);
    }
    if pair.pending_initialization {
        let mut result=TransferResult::default();
        let status=unsafe{ql_dx12_native_image_initialize_drain(pair.claim.adapter,pair.pending_token,&mut result)};
        if !receipt_valid(result) || result.drain_complete!=1 {
            with_registry(|r|r[index].operating=false);
            return cleanup_error(pair,if status<0{status}else{BUSY});
        }
        with_registry(|r|r[index].pending_initialization=false);
    }
    let unbound = unsafe { ql_dx12_wddm_unbind_image(pair.wddm_owner) };
    if unbound < 0 {
        with_registry(|registry| registry[index].operating = false);
        return cleanup_error(pair, unbound);
    }
    with_registry(|registry| registry[index].wddm_owner = 0);

    let status = if pair.token == 0 {
        0
    } else {
        unsafe { ql_dx12_native_image_destroy(pair.claim.adapter, pair.token) }
    };

    if status < 0 {
        with_registry(|registry| registry[index].operating = false);
        return cleanup_error(pair, status);
    }
    with_registry(|r|r[index].token=0);
    if pair.pending_token!=0 {
        let status=unsafe{ql_dx12_native_image_destroy(pair.claim.adapter,pair.pending_token)};
        if status<0{with_registry(|r|r[index].operating=false);return cleanup_error(pair,status);}
        with_registry(|r|r[index].pending_token=0);
    }
    if let Some(parent)=pair.pending_parent{crate::native_resources::release_image_heap(parent);}
    if let Some(parent)=pair.placement_parent{crate::native_resources::release_image_heap(parent);}
    if pair.sparse!=0{sparse_images::destroy(pair);}
    with_registry(|registry| registry[index] = Pair::vacant());
    if pair.logical_states!=0{unsafe{ql_dx12_native_recording_free((pair.logical_states as *mut u32).cast());}}
    release_claim(pair.claim);
    0
}

/// RetireDevice collects these hidden failed-creation owners before checking
/// children. Failed drain retains the exact image, actual work and native keys;
/// cleanup permission never converts the failed creation into success.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_images_collect(device: usize, cookie: u64) -> i32 {
    let mut first_error = 0;

    for index in 0..PAIR_CAPACITY {
        let pair = with_registry(|registry| {
            let pair = &mut registry[index];

            if pair.state != State::Rollback
                || pair.device != device
                || pair.device_cookie != cookie
                || pair.operating
            {
                return None;
            }
            pair.operating = true;
            Some(*pair)
        });

        if let Some(pair) = pair {
            let status = cleanup(index, pair);

            if status < 0 && first_error >= 0 {
                first_error = status;
            }
        }
    }
    first_error
}

/// The caller owns valid immutable heap/resource snapshots and distinct output
/// storage for this synchronous operation. Genuine runtime cookies are copied by
/// C only after this returns success. Internal image ownership precedes any GPU
/// attempt and survives every failed publication until actual safe cleanup.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_images_create(
    device:usize,cookie:u64,heap:usize,resource:usize,heap_shape:*const HeapShape,
    image_shape:*const ImageShape,output:*mut Created,
)->i32 {unsafe{images_create(device,cookie,heap,resource,0,heap_shape,image_shape,output,None)}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_images_create_public(
    device:usize,cookie:u64,heap:usize,resource:usize,runtime_resource:usize,
    heap_shape:*const HeapShape,image_shape:*const ImageShape,output:*mut Created,
)->i32 {
    if runtime_resource==0{return INVALID;}
    unsafe{images_create(device,cookie,heap,resource,runtime_resource,heap_shape,image_shape,output,None)}
}

#[derive(Clone,Copy)]
pub(crate) struct OpenImage {pub blob:u32,pub allocation:u32,pub kernel_resource:u32,pub facts:ImageSharedAllocation}
pub(crate) unsafe fn images_create(
    device: usize,
    cookie: u64,
    heap: usize,
    resource: usize,
    runtime_resource:usize,
    heap_shape: *const HeapShape,
    image_shape: *const ImageShape,
    output: *mut Created,
    open:Option<OpenImage>,
) -> i32 {
    if heap_shape.is_null() || image_shape.is_null() || output.is_null() {
        return INVALID;
    }
    let heap_shape = unsafe { heap_shape.read() };
    let shape = unsafe { image_shape.read() };

    if !heap_shape.supported() || !heap_shape.accepts(&shape) || !shape.supported(IMAGE_LAYOUT_OPAQUE) {
        return INVALID;
    }
    let wddm = match native_objects::wddm_resource_callbacks(device, cookie) {
        Ok(wddm) => wddm,
        Err(status) => return status,
    };
    let logical_state_count=shape.mip_levels*if shape.resource_type==IMAGE_RESOURCE_TEXTURE3D{1}else{shape.depth_or_array}*resource_plane_count(shape.format);
    let logical_states=unsafe{ql_dx12_native_recording_allocate(logical_state_count as usize*core::mem::size_of::<u32>())} as *mut u32;
    if logical_states.is_null(){return NO_MEMORY;}
    for subresource in 0..logical_state_count{unsafe{logical_states.add(subresource as usize).write(shape.initial_state);}}
    let claim =
        match native_objects::claim_pair(device, cookie, heap, resource, PairedBacking::Image) {
            Ok(claim) => claim,
            Err(status) => {unsafe{ql_dx12_native_recording_free(logical_states.cast());}return status;},
        };
    let index = with_registry(|registry| {
        let index = registry
            .iter()
            .position(|pair| pair.state == State::Vacant)?;
        registry[index] = Pair {
            state: State::Creating,
            device,
            device_cookie: cookie,
            heap,
            resource,
            claim,
            resource_type: shape.resource_type,
            depth_or_array: shape.depth_or_array,
            sample_count: shape.sample_count,sample_quality:shape.sample_quality,
            mip_levels:shape.mip_levels,
            width: shape.width as u32,
            height: shape.height,
            format: shape.format,
            layout: shape.layout,
            resource_flags:shape.resource_flags,initial_state:shape.initial_state,logical_states:logical_states as usize,logical_state_count,
            primary:heap_shape.heap_flags & IMAGE_HEAP_PRIMARY != 0,
            heap_bytes: heap_shape.byte_size,
            resource_alignment:heap_shape.resource_alignment(&shape),
            ..Pair::vacant()
        };
        Some(index)
    });
    let Some(index) = index else {
        release_claim(claim);
        unsafe{ql_dx12_native_recording_free(logical_states.cast());}
        return NO_MEMORY;
    };
    let mut image = ImageResult::default();
    let mut blob = 0;
    let status = (|| {
        let request = shape.request();
        if !selected_sample_quality(claim.adapter,shape.sample_count,shape.sample_quality){return Err(0x8000_4002u32 as i32);}
        let mut heap_shape = heap_shape;
        let mut effective_heap_bytes = heap_shape.byte_size;
        let raw=if open.is_none() {
            let (raw,requirements)=query_backend_in_pool(claim.adapter,&request,shape.mip_levels,heap_shape.resource_alignment(&shape),heap_shape.memory_pool)?;
            if effective_heap_bytes == u64::MAX {
                effective_heap_bytes = requirements.resource_data_size;
                heap_shape.byte_size = effective_heap_bytes;
                with_registry(|registry| registry[index].heap_bytes = effective_heap_bytes);
            }
            if effective_heap_bytes<requirements.resource_data_size{return Err(INVALID);}
            Some(raw)
        }else{None};
        let export = if wddm.is_some() {
            &mut blob
        } else {
            core::ptr::null_mut()
        };
        let status = if let Some(open)=open {
            unsafe{ql_dx12_native_image_import_in_pool(claim.adapter,open.blob,&open.facts,heap_shape.memory_pool,&mut image)}
        }else{unsafe {
            ql_dx12_native_image_create_mips_in_pool(
                claim.adapter,
                &request,
                shape.mip_levels,
                effective_heap_bytes,
                heap_shape.memory_pool,
                &mut image,
                export,
            )
        }};
        with_registry(|registry| {
            registry[index].token = image.token;
            registry[index].shared_id = open.map_or(blob,|o|o.blob);
            registry[index].allocation_bytes = image.allocation_size;
            registry[index].linear_offset = image.linear_offset;
            registry[index].row_pitch = image.row_pitch;
            registry[index].depth_pitch = image.depth_pitch;
            registry[index].array_pitch = image.array_pitch;
        });

        if status < 0 {
            return Err(status);
        }
        if image.version != IMAGE_VERSION
            || image.size as usize != core::mem::size_of::<ImageResult>()
            || image.token == 0
            || image.allocation_size != effective_heap_bytes
            || !image.alignment.is_power_of_two() || image.alignment>heap_shape.resource_alignment(&shape) ||
                heap_shape.resource_alignment(&shape)%image.alignment!=0 || raw.is_some_and(|raw|image.alignment!=raw.alignment)
            || image.properties & memory_properties_for_pool(heap_shape.memory_pool) != memory_properties_for_pool(heap_shape.memory_pool)
            || image.reserved != 0
            || (image.linear_offset, image.row_pitch, image.depth_pitch, image.array_pitch) !=
                if let Some(raw)=raw{(raw.linear_offset,raw.row_pitch,raw.depth_pitch,raw.array_pitch)}
                else{let facts=open.expect("opened image facts").facts;(facts.linear_offset,facts.row_pitch,facts.depth_pitch,facts.array_pitch)}
        {
            return Err(FAIL);
        }
        if open.is_none() {
        let mut result = TransferResult::default();
        let status =
            unsafe { ql_dx12_native_image_initialize(claim.adapter, image.token, &mut result) };
        let observed = initialization_observed(status, result);
        with_registry(|registry| {
            registry[index].initialization_pending = result.attempted != 0 && !observed
        });

        if status < 0 {
            return Err(status);
        }
        if !observed {
            return Err(FAIL);
        }
        }
        let status = native_objects::ql_dx12_native_external_child_publish(claim.child);

        if status < 0 {
            return Err(status);
        }
        if let Some((runtime, callbacks)) = wddm {
            let mut owner = 0;
            let status = if let Some(open)=open {
                unsafe{ql_dx12_wddm_open_native_image(&callbacks,runtime,runtime_resource,
                    open.kernel_resource,open.allocation,image.allocation_size,&mut owner)}
            }else if runtime_resource!=0 {
                let mut facts=ImageSharedAllocation::default();
                let status=unsafe{ql_dx12_native_image_shared_allocation(claim.adapter,image.token,&mut facts)};
                if status<0{return Err(status);}
                unsafe{ql_dx12_wddm_bind_native_image(&callbacks,runtime,runtime_resource,blob,
                    &heap_shape,&shape,&facts,&mut owner)}
            }else{
                unsafe{ql_dx12_wddm_bind_image(&callbacks,runtime,blob,image.allocation_size,&mut owner)}
            };
            // Even incomplete successful OS associations must survive for rollback.
            with_registry(|registry| registry[index].wddm_owner = owner);
            if status < 0 {
                return Err(status);
            }
        }
        Ok(())
    })();

    if let Err(status) = status {
        if status == 0x887A_0005u32 as i32 {
            let _ = unsafe { ql_dx12_native_parent_fault(claim.adapter, status) };
        }
        let pair = with_registry(|registry| {
            let pair = &mut registry[index];
            pair.state = State::Rollback;
            pair.original_error = status;
            pair.operating = true;
            *pair
        });
        let _ = cleanup(index, pair);
        return status;
    }
    with_registry(|registry| registry[index].state = State::Live);
    unsafe {
        output.write(Created {
            heap_cookie: claim.heap_cookie,
            resource_cookie: claim.resource_cookie,
        })
    };
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_images_retire(
    device: usize,
    cookie: u64,
    heap: usize,
    heap_cookie: u64,
    resource: usize,
    resource_cookie: u64,
) -> i32 {
    let owned = with_registry(|registry| {
        let index = registry
            .iter()
            .position(|pair| {
                matches!(pair.state, State::Live | State::Retiring)
                    && pair.device == device
                    && pair.device_cookie == cookie
                    && pair.heap == heap
                    && pair.claim.heap_cookie == heap_cookie
                    && pair.resource == resource
                    && pair.claim.resource_cookie == resource_cookie
            })
            .ok_or(INVALID)?;
        let pair = &mut registry[index];

        if pair.operating || pair.references != 0 {
            return Err(BUSY);
        }
        pair.state = State::Retiring;
        pair.operating = true;
        Ok((index, *pair))
    });
    match owned {
        Ok((index, pair)) => cleanup(index, pair),
        Err(status) => status,
    }
}

/// Only the exact live native image can reveal its device-owned KMT handle.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_images_allocation(
    device: usize,
    cookie: u64,
    resource: usize,
    resource_cookie: u64,
) -> u32 {
    with_registry(|registry| {
        let pair=registry.iter().find(|p|p.state==State::Live && !p.operating && p.device==device &&
            p.device_cookie==cookie && p.resource==resource && p.claim.resource_cookie==resource_cookie);
        match pair {
            Some(p) if p.pending_mapping==0=>p.placement_parent.map_or_else(||unsafe{ql_dx12_wddm_image_allocation(p.wddm_owner)},|h|h.allocation),
            _=>0,
        }
    })
}

/// Immutable committed image geometry under the existing common policy lock.
/// Linear backing carries its real row/slice strides; optimal backing does not.
pub unsafe fn reflection_locked(
    device: usize,
    cookie: u64,
    resource: usize,
    resource_cookie: u64,
    subresource: u32,
) -> Option<Result<(NativeRequirements, u32, [u64; 3]), i32>> {
    let registry = unsafe { &*REGISTRY.0.get() };
    let pair = registry.iter().find(|p| {
        p.state == State::Live
            && p.device == device
            && p.device_cookie == cookie
            && p.resource == resource
            && p.claim.resource_cookie == resource_cookie
    })?;
    Some(if subresource != 0 && (pair.array_pitch == 0 || subresource >= pair.depth_or_array) {
        Err(INVALID)
    } else if pair.operating {
        Err(BUSY)
    } else {
        Ok((
            NativeRequirements {
                resource_data_size: pair.heap_bytes,
                resource_data_alignment: pair.resource_alignment,
                layout: pair.layout,
                reserved: 0,
            },
            if pair.pending_mapping!=0{0}else{pair.placement_parent.map_or_else(||unsafe{ql_dx12_wddm_image_allocation(pair.wddm_owner)},|h|h.allocation)},
            [pair.placement_offset + pair.linear_offset + u64::from(subresource) * pair.array_pitch, pair.row_pitch, pair.depth_pitch],
        ))
    })
}

/// A unique same-device image reference. Physical consumers pin initialized
/// backing; reserved logical descriptors/recordings pin the resource generation.
/// A physical view must be destroyed before releasing its backing reference.
pub struct ImageLease {
    index: usize,
    resource_cookie: u64,
    adapter: usize,
    token: u64,
    resource_type: u32,
    depth_or_array: u32,
    sample_count: u32,
    sample_quality:u32,
    mip_levels:u32,
    width: u32,
    height: u32,
    format: u32,
    resource_flags:u32,
    logical:bool,
}

impl ImageLease {
    #[allow(dead_code)]
    pub(crate) unsafe fn names_allocation_locked(&self,allocation:u32)->bool{
        if allocation==0{return false;}
        let p=unsafe{(*REGISTRY.0.get())[self.index]};
        assert!(p.state==State::Live && p.claim.resource_cookie==self.resource_cookie && p.references!=0);
        if p.sparse!=0{unsafe{sparse_images::names_pair_locked(p,allocation)}}else{p.placement_parent.map_or_else(||unsafe{ql_dx12_wddm_image_allocation(p.wddm_owner)},|h|h.allocation)==allocation}
    }

    pub fn is_depth(&self)->bool{depth_resource_role(self.format,self.resource_flags)}
    pub fn sampled_view_format(&self,view:u32)->bool{
        if self.is_depth() && matches!(self.format,39|53){return matches!((self.format,view),(39,41)|(53,56));}
        sampled_view_format(self.format,view)
    }
    pub fn attachment_view_format(&self,view:u32)->bool{
        self.is_depth()==supported_depth_format(view) && attachment_view_format(self.format,view)
    }
    pub fn copy_format_compatible(&self,other:&Self)->bool{
        if self.is_depth()||other.is_depth(){copy_resource_format_compatible(self.format,other.format)}else{copy_color_format_compatible(self.format,other.format)}
    }

    /// The caller holds the common policy lock and this exact resource lease.
    pub unsafe fn current_token_locked(&self)->Result<u64,i32>{
        let p=unsafe{&(*REGISTRY.0.get())[self.index]};
        assert!(p.state==State::Live && p.claim.resource_cookie==self.resource_cookie && p.references!=0);
        if p.operating || p.offered || p.pending_mapping!=0 || p.initialization_pending{return Err(BUSY);}
        if let Some(parent)=p.placement_parent{unsafe{crate::native_resources::image_heap_available_locked(parent)}?;}
        if p.sparse!=0{unsafe{sparse_images::ready_locked(*p)}?;}
        if p.token==0{return Err(INVALID);}
        Ok(p.token)
    }
    pub fn logical(&self)->bool{self.logical}
    pub unsafe fn accept_simultaneous_use_locked(&self){
        let pair=unsafe{&mut (*REGISTRY.0.get())[self.index]};
        assert!(pair.state==State::Live && pair.claim.resource_cookie==self.resource_cookie && pair.references!=0);
        unsafe{decay_simultaneous_pair_locked(pair);}
    }

    pub fn supports_state(&self,state:u32)->bool{
        state==0 || matches!(state,0x400|0x800) || (!self.is_depth() && ((state==0x2000 && self.sample_count>1)||(state==0x1000 && self.sample_count==1))) || read_state_supported(self.is_depth(),self.resource_flags,state) || (state==IMAGE_STATE_UNORDERED_ACCESS && self.storage_allowed()) || (state==(if self.is_depth(){IMAGE_STATE_DEPTH_WRITE}else{IMAGE_STATE_RENDER_TARGET}) && self.attachment_allowed())
    }
    /// The caller holds the common policy lock and this lease pins the image.
    /// Commit only after the selected queue confirms acceptance, never on poll.
    /// The common policy lock orders the logical state with later hydration.
    pub unsafe fn commit_logical_state_locked(&self,state:u32){
        let pair=unsafe{&mut (*REGISTRY.0.get())[self.index]};
        assert!(pair.state==State::Live && pair.claim.resource_cookie==self.resource_cookie && pair.references!=0,"accepted image state owns the exact retained generation");

        let state=if pair.resource_flags&IMAGE_RESOURCE_SIMULTANEOUS_ACCESS!=0{0}else{state};
        for index in 0..pair.logical_state_count{unsafe{(pair.logical_states as *mut u32).add(index as usize).write(state);}}
    }
    pub fn subresource_count(&self)->u32{self.mip_levels*self.array_layers()*resource_plane_count(self.format)}
    /// The common policy lock and retained generation protect this CPU ledger.
    pub unsafe fn logical_subresource_state_locked(&self,subresource:u32)->u32{
        let pair=unsafe{&(*REGISTRY.0.get())[self.index]};
        assert!(pair.state==State::Live && pair.claim.resource_cookie==self.resource_cookie && pair.references!=0 && subresource<pair.logical_state_count,"image subresource state belongs to the retained generation");
        unsafe{(pair.logical_states as *const u32).add(subresource as usize).read()}
    }
    /// State storage is allocated before image publication, so accepted-submit
    /// bookkeeping cannot fail allocation after GPU work has been accepted.
    pub unsafe fn commit_subresource_state_locked(&self,subresource:u32,state:u32){
        if subresource==u32::MAX{unsafe{self.commit_logical_state_locked(state);}return;}
        let pair=unsafe{&mut (*REGISTRY.0.get())[self.index]};
        assert!(pair.state==State::Live && pair.claim.resource_cookie==self.resource_cookie && pair.references!=0 && subresource<pair.logical_state_count,"accepted state retains the exact image subresource generation");
        let state=if pair.resource_flags&IMAGE_RESOURCE_SIMULTANEOUS_ACCESS!=0{0}else{state};
        unsafe{(pair.logical_states as *mut u32).add(subresource as usize).write(state);}
    }
    pub fn attachment_allowed(&self)->bool{self.resource_flags & if self.is_depth(){IMAGE_RESOURCE_DEPTH_STENCIL}else{IMAGE_RESOURCE_RENDER_TARGET} !=0}
    pub fn footprint_format(&self,subresource:u64,footprint:u32)->bool{
        image_subresource_parts(self.format,self.mip_levels,self.array_layers(),subresource)
            .is_some_and(|(_,_,plane)|plane_footprint_format(self.format,plane,footprint))
    }
    pub fn storage_allowed(&self)->bool{self.resource_flags&IMAGE_RESOURCE_DEPTH_STENCIL==0 && formats::image_storage_format(self.format) && self.sample_count==1}
    pub fn adapter(&self) -> usize {
        self.adapter
    }

    pub fn token(&self) -> u64 {
        self.token
    }

    pub fn extent(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn array_layers(&self) -> u32 {
        if self.resource_type == IMAGE_RESOURCE_TEXTURE3D {
            1
        } else {
            self.depth_or_array
        }
    }

    pub fn subresource_extent(&self,index:u64)->Option<(u32,u32,u32)> {
        let (mip,_,_)=image_subresource_parts(self.format,self.mip_levels,self.array_layers(),index)?;
        Some(((self.width>>mip).max(1),(self.height>>mip).max(1),(self.depth()>>mip).max(1)))
    }
    pub fn view_slices_at(&self,mip:u32)->u32 {
        if mip>=self.mip_levels{0}else if self.resource_type==IMAGE_RESOURCE_TEXTURE3D{(self.depth()>>mip).max(1)}else{self.array_layers()}
    }
    pub fn mip_levels(&self)->u32{self.mip_levels}
    pub fn sample_quality(&self)->u32{self.sample_quality}
    pub fn sample_count(&self) -> u32 {
        self.sample_count
    }

    pub fn depth(&self) -> u32 {
        if self.resource_type == IMAGE_RESOURCE_TEXTURE3D {
            self.depth_or_array
        } else {
            1
        }
    }

    pub fn view_slices(&self) -> u32 {
        self.depth_or_array
    }

    pub fn resource_type(&self) -> u32 {
        self.resource_type
    }

    pub fn format(&self) -> u32 {
        self.format
    }
}

unsafe fn decay_simultaneous_pair_locked(pair:&mut Pair){
    if pair.resource_flags&IMAGE_RESOURCE_SIMULTANEOUS_ACCESS==0{return;}
    for index in 0..pair.logical_state_count{unsafe{(pair.logical_states as *mut u32).add(index as usize).write(0);}}
}
// Only accepted submissions call this while retained views pin the exact generation.
pub unsafe fn accept_simultaneous_image_use_locked(device:usize,cookie:u64,resource:usize,generation:u64){
    if resource==0{return;}
    let pair=unsafe{&mut *REGISTRY.0.get()}.iter_mut().find(|p|p.state==State::Live && p.device==device && p.device_cookie==cookie && p.resource==resource && p.claim.resource_cookie==generation && p.references!=0).expect("accepted descriptor retains its exact image");
    unsafe{decay_simultaneous_pair_locked(pair);}
}

pub fn retain_recorded_image(device:usize,cookie:u64,resource:usize,resource_cookie:u64)->Result<ImageLease,i32>{
    retain_image(device,cookie,resource,resource_cookie,true)
}
/// Queue ownership excludes physical replacement while a submitted payload is
/// active. Recording owns the logical image generation,not a stale backing key.
/// Caller holds the policy lock; pending owners identify the current exact
/// allocation even while Offer has temporarily excluded normal image access.
#[allow(dead_code)]
pub(crate) unsafe fn token_names_allocation_locked(device:usize,cookie:u64,token:u64,allocation:u32)->bool{
    if token==0 || allocation==0{return false;}
    let r=unsafe{&*REGISTRY.0.get()};
    r.iter().any(|p|p.state==State::Live && p.device==device && p.device_cookie==cookie && p.token==token &&
        (if p.sparse!=0{unsafe{sparse_images::names_pair_locked(*p,allocation)}}else{p.placement_parent.map_or_else(||unsafe{ql_dx12_wddm_image_allocation(p.wddm_owner)},|h|h.allocation)==allocation}))
}
#[allow(dead_code)]
pub(crate) unsafe fn resource_names_allocation_locked(device:usize,cookie:u64,resource:usize,generation:u64,allocation:u32)->bool{
    if resource==0 || allocation==0{return false;}
    let r=unsafe{&*REGISTRY.0.get()};
    r.iter().any(|p|p.state==State::Live && p.device==device && p.device_cookie==cookie && p.resource==resource && p.claim.resource_cookie==generation &&
        (if p.sparse!=0{unsafe{sparse_images::names_pair_locked(*p,allocation)}}else{p.placement_parent.map_or_else(||unsafe{ql_dx12_wddm_image_allocation(p.wddm_owner)},|h|h.allocation)==allocation}))
}
pub fn resolve_image_token(image:&ImageLease)->Result<u64,i32>{
    unsafe{ql_dx12_policy_lock();}
    let token=unsafe{image.current_token_locked()};
    unsafe{ql_dx12_policy_unlock();}
    token
}
pub fn retain_descriptor_image(device:usize,cookie:u64,resource:usize,resource_cookie:u64)->Result<ImageLease,i32>{
    retain_image(device,cookie,resource,resource_cookie,true)
}
pub fn retain_initialized_image(device:usize,cookie:u64,resource:usize,resource_cookie:u64)->Result<ImageLease,i32>{
    retain_image(device,cookie,resource,resource_cookie,false)
}
fn retain_image(
    device: usize,
    device_cookie: u64,
    resource: usize,
    resource_cookie: u64,
    descriptor:bool,
) -> Result<ImageLease, i32> {
    let lease = native_objects::with_device_admission(device, device_cookie, || {
        // Native admission owns the one common lock. This image-registry
        // validation and count commit must not acquire another lock or call C.
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let index = registry
            .iter()
            .position(|pair| {
                pair.state == State::Live
                    && pair.device == device
                    && pair.device_cookie == device_cookie
                    && pair.resource == resource
                    && pair.claim.resource_cookie == resource_cookie
                    && ((descriptor && pair.reserved) || (pair.token!=0 && !pair.initialization_pending && pair.pending_mapping==0))
            })
            .ok_or(INVALID)?;
        let pair = &mut registry[index];

        if pair.offered || pair.operating {
            return Err(BUSY);
        }
        let logical=descriptor && pair.reserved;
        if !logical && pair.sparse!=0{unsafe{sparse_images::ready_locked(*pair)}?;}
        if logical && pair.recording_references==u32::MAX{return Err(BUSY);}
        pair.references = pair.references.checked_add(1).ok_or(BUSY)?;
        if logical{pair.recording_references+=1;}
        Ok(ImageLease {
            logical,
            index,
            resource_cookie,
            adapter: pair.claim.adapter,
            token: pair.token,
            resource_type: pair.resource_type,
            depth_or_array: pair.depth_or_array,
            sample_count: pair.sample_count,sample_quality:pair.sample_quality,
            mip_levels:pair.mip_levels,
            width: pair.width,
            height: pair.height,
            format: pair.format,
            resource_flags:pair.resource_flags,
        })
    })?;
    let status = unsafe { ql_dx12_native_parent_status(lease.adapter) };

    if status < 0 {
        release_initialized_image(lease);
        return Err(status);
    }

    Ok(lease)
}

pub fn release_initialized_image(lease: ImageLease) {
    with_registry(|registry| {
        let pair = &mut registry[lease.index];
        assert!(
            pair.state == State::Live
                && pair.claim.resource_cookie == lease.resource_cookie
                && (lease.logical || pair.token == lease.token)
                && pair.references != 0,
            "image view owns exact initialized image reference"
        );
        pair.references -= 1;
        if lease.logical{assert!(pair.recording_references!=0);pair.recording_references-=1;}
    });
}

/// Query immutable admitted image metadata only. No token, mapped address, row
/// pitch, allocation padding contents or raw Vulkan handle is exposed to C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_images_query_extent(
    device: usize,
    cookie: u64,
    resource: usize,
    resource_cookie: u64,
    output: *mut ImageInfo,
) -> i32 {
    if output.is_null() {
        return INVALID;
    }
    let result = with_registry(|registry| {
        let pair = registry
            .iter()
            .find(|pair| {
                pair.state == State::Live
                    && pair.device == device
                    && pair.device_cookie == cookie
                    && pair.resource == resource
                    && pair.claim.resource_cookie == resource_cookie
            })
            .ok_or(INVALID)?;

        if pair.operating {
            return Err(BUSY);
        }
        Ok(ImageInfo {
            version: IMAGE_VERSION,
            bytes: core::mem::size_of::<ImageInfo>() as u32,
            width: pair.width,
            height: pair.height,
            format: pair.format,
            layout: pair.layout,
            heap_bytes: pair.heap_bytes,
            allocation_bytes: pair.allocation_bytes,
            initial_state: pair.initial_state,
            reserved: 0,
        })
    });
    match result {
        Ok(info) => {
            unsafe { output.write(info) };
            0
        }
        Err(status) => status,
    }
}

/// One exact allocation owner pinned while its runtime residency callback runs.
pub fn residency_heap_for_resource(
    device: usize,
    cookie: u64,
    resource: usize,
    resource_cookie: u64,
) -> Result<(usize, u64), i32> {
    native_objects::with_device_admission(device, cookie, || {
        let registry = unsafe { &*REGISTRY.0.get() };
        let pair = registry.iter().find(|p| {
            p.state == State::Live && p.device == device && p.device_cookie == cookie
                && p.resource == resource && p.claim.resource_cookie == resource_cookie
                && p.placement_parent.is_none() && p.sparse == 0
        }).ok_or(INVALID)?;
        Ok((pair.heap, pair.claim.heap_cookie))
    })
}

pub struct ResidencyLease {
    index: usize,
    heap_cookie: u64,
    pub allocation: u32,
}
pub fn retain_residency(
    device: usize,
    cookie: u64,
    heap: usize,
    heap_cookie: u64,
    operation: u32,
) -> Result<ResidencyLease, i32> {
    native_objects::with_device_admission(device, cookie, || {
        let registry = unsafe { &*REGISTRY.0.get() };
        let index = registry
            .iter()
            .position(|p| {
                p.state == State::Live
                    && p.device == device
                    && p.device_cookie == cookie
                    && p.heap == heap
                    && p.claim.heap_cookie == heap_cookie
            })
            .ok_or(INVALID)?;
        let allocation=unsafe{ql_dx12_wddm_image_allocation(registry[index].wddm_owner)};
        if allocation==0{return Err(INVALID);}
        if operation>=2 && unsafe{ql_dx12_native_allocation_pending_locked(device,cookie,allocation,u8::from(!(operation==3 && registry[index].offered)))!=0}{return Err(BUSY);}
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let pair = &mut registry[index];
        if operation > 3
            || pair.operating
            || (operation <= 1 && pair.offered)
            // Live descriptors and CPU recordings do not imply GPU activity;
            // the caller fences GPU use before Evict of this exact allocation.
        {
            return Err(BUSY);
        }
        let allocation = unsafe { ql_dx12_wddm_image_allocation(pair.wddm_owner) };
        if allocation == 0 {
            return Err(INVALID);
        }
        pair.references = pair.references.checked_add(1).ok_or(BUSY)?;
        pair.operating = true;
        Ok(ResidencyLease {
            index,
            heap_cookie,
            allocation,
        })
    })
}
/// Caller holds the shared native policy lock and a live operation lease.
pub unsafe fn commit_offered_locked(lease: &ResidencyLease, offered: bool) {
    let registry = unsafe { &mut *REGISTRY.0.get() };
    let pair = &mut registry[lease.index];
    assert!(
        pair.state == State::Live
            && pair.claim.heap_cookie == lease.heap_cookie
            && pair.operating
            && pair.references != 0,
        "offer commit pins exact generation"
    );
    pair.offered = offered;
}
pub fn release_residency(lease: ResidencyLease) {
    with_registry(|registry| {
        let pair = &mut registry[lease.index];
        assert!(
            pair.state == State::Live
                && pair.claim.heap_cookie == lease.heap_cookie
                && pair.operating
                && pair.references != 0,
            "residency pin retains exact heap generation"
        );
        pair.references -= 1;
        pair.operating = false;
    });
}

unsafe extern "C" {
    fn ql_dx12_native_image_create_placed_mips(adapter:usize,heap:u64,offset:u64,request:*const ImageRequest,mips:u32,output:*mut ImageResult)->i32;
    fn ql_dx12_native_image_ready(adapter:usize,token:u64)->i32;
    fn ql_dx12_wddm_map_reserved(owner:usize,allocation:u32,offset:u64,bytes:u64,accepted:*mut u32)->i32;
    fn ql_dx12_wddm_poll_reserved(owner:usize)->i32;
}
/// One whole-image mapping, ordered by the existing native queue worker.
/// The resource retains accepted/potentially active owners until actual OS free.
pub struct ImagePlacementLease {
    index:usize,cookie:u64,sequence:u64,offset:u64,started:bool,
    heap:Option<crate::native_resources::ImageHeapLease>,
    source:Option<(usize,u64)>,zero:bool,sparse:Option<sparse_images::Lease>,
}
pub fn retain_placement(device:usize,cookie:u64,resource:usize,resource_cookie:u64,
    heap:usize,heap_cookie:u64,offset:u64,tiles:u32)->Result<ImagePlacementLease,i32>{
    if sparse_images::active(device,cookie,resource,resource_cookie){return sparse_images::retain_whole(device,cookie,resource,resource_cookie,heap,heap_cookie,offset,tiles);}
    match native_objects::wddm_resource_callbacks(device,cookie)?{
        Some((_,c)) if c.create_paging!=0 && c.destroy_paging!=0 && c.map_gpuva!=0=>(),
        _=>return Err(0x8000_4002u32 as i32),
    }
    let (index,flags,bytes,sequence)=native_objects::with_device_admission(device,cookie,||{
        let r=unsafe{&mut *REGISTRY.0.get()};
        let index=r.iter().position(|p|p.state==State::Live && p.device==device && p.device_cookie==cookie &&
            p.resource==resource && p.claim.resource_cookie==resource_cookie).ok_or(INVALID)?;
        let p=&mut r[index];
        if !p.reserved || (tiles!=0 && u64::from(tiles)*IMAGE_HEAP_ALIGNMENT!=p.heap_bytes){return Err(INVALID);}
        if (p.operating && p.mapping_references==0) || p.references==u32::MAX || p.mapping_references==u32::MAX{return Err(BUSY);}
        let sequence=p.mapping_sequence.checked_add(1).ok_or(NO_MEMORY)?;
        p.mapping_sequence=sequence;p.references+=1;p.mapping_references+=1;
        Ok((index,p.resource_flags,p.heap_bytes,sequence))
    })?;
    let held=crate::native_resources::retain_image_heap(device,cookie,heap,heap_cookie,flags,offset,bytes);
    match held {
        Ok(heap)=>Ok(ImagePlacementLease{index,cookie:resource_cookie,sequence,offset,started:false,heap:Some(heap),source:None,zero:false,sparse:None}),
        Err(e)=>{with_registry(|r|{r[index].references-=1;r[index].mapping_references-=1;});Err(e)}
    }
}
/// Whole NULL mappings own no substitute image or memory allocation.
pub fn retain_zero_placement(device:usize,cookie:u64,resource:usize,generation:u64,tiles:u32)->Result<ImagePlacementLease,i32>{
    if sparse_images::active(device,cookie,resource,generation){return sparse_images::retain_whole(device,cookie,resource,generation,0,0,0,tiles);}
    native_objects::with_device_admission(device,cookie,||{
        let r=unsafe{&mut *REGISTRY.0.get()};let index=r.iter().position(|p|p.state==State::Live && p.device==device &&
            p.device_cookie==cookie && p.resource==resource && p.claim.resource_cookie==generation).ok_or(INVALID)?;
        let p=r[index];if !p.reserved || (tiles!=0 && u64::from(tiles)*IMAGE_HEAP_ALIGNMENT!=p.heap_bytes){return Err(INVALID);}
        if (p.operating && p.mapping_references==0) || p.offered || p.references==u32::MAX || p.mapping_references==u32::MAX{return Err(BUSY);}
        let sequence=p.mapping_sequence.checked_add(1).ok_or(NO_MEMORY)?;
        r[index].mapping_sequence=sequence;r[index].references+=1;r[index].mapping_references+=1;
        Ok(ImagePlacementLease{index,cookie:generation,sequence,offset:0,started:false,heap:None,source:None,zero:true,sparse:None})
    })
}
/// Whole identical-image mapping copies borrow the source at ordered service,
/// then own an independent physical heap pin and retained Vulkan image alias.
pub fn retain_mapping_copy(device:usize,cookie:u64,destination:usize,destination_cookie:u64,
    source:usize,source_cookie:u64,tiles:u32)->Result<ImagePlacementLease,i32>{
    if sparse_images::active(device,cookie,destination,destination_cookie){return sparse_images::retain_copy(device,cookie,destination,destination_cookie,0,source,source_cookie,0,tiles);}
    native_objects::with_device_admission(device,cookie,||{
        let r=unsafe{&mut *REGISTRY.0.get()};
        let find=|resource,generation|r.iter().position(|p|p.state==State::Live && p.device==device &&
            p.device_cookie==cookie && p.resource==resource && p.claim.resource_cookie==generation);
        let index=find(destination,destination_cookie).ok_or(INVALID)?;
        let source=find(source,source_cookie).ok_or(INVALID)?;
        let d=r[index];let s=r[source];
        if !d.reserved || !s.reserved || tiles==0 || u64::from(tiles)*IMAGE_HEAP_ALIGNMENT!=d.heap_bytes ||
            d.heap_bytes!=s.heap_bytes{return Err(INVALID);}
        if (d.resource_type,d.width,d.height,d.depth_or_array,d.format,d.mip_levels,d.sample_count,d.sample_quality,d.resource_flags)!=
            (s.resource_type,s.width,s.height,s.depth_or_array,s.format,s.mip_levels,s.sample_count,s.sample_quality,s.resource_flags){return Err(0x80004002u32 as i32);}
        // An earlier queued mapping may be executing right now. Retain its
        // logical identity; this copy resolves backing only at its service turn.
        for at in [index,source]{let p=r[at];if (p.operating && p.mapping_references==0) || p.offered ||
            p.references==u32::MAX || p.mapping_references==u32::MAX{return Err(BUSY);}}
        let sequence=d.mapping_sequence.checked_add(1).ok_or(NO_MEMORY)?;
        r[index].mapping_sequence=sequence;r[index].references+=1;r[index].mapping_references+=1;
        if source!=index{r[source].references+=1;r[source].mapping_references+=1;}
        Ok(ImagePlacementLease{index,cookie:destination_cookie,sequence,offset:0,started:false,heap:None,source:Some((source,source_cookie)),zero:false,sparse:None})
    })
}
pub fn service_placement(lease:&mut ImagePlacementLease)->i32{
    if let Some(l)=&mut lease.sparse{return sparse_images::service(l);}
    let pair=with_registry(|r|{
        let p=r[lease.index];assert!(p.state==State::Live && p.claim.resource_cookie==lease.cookie);
        if p.operating || p.references!=p.mapping_references+p.recording_references ||
            (p.pending_mapping!=0 && p.pending_mapping!=lease.sequence){return Err(BUSY);}
        if let Some((index,generation))=lease.source{
            let source=r[index];assert!(source.state==State::Live && source.claim.resource_cookie==generation);
            if index==lease.index{return Ok(None);}
            if source.operating || source.offered || source.pending_mapping!=0{return Err(BUSY);}
            if lease.heap.is_none() && !lease.zero && p.pending_mapping==0{
                if source.placement_parent.is_none() && source.token==0{lease.zero=true;}
                else{let parent=source.placement_parent.ok_or(0x80004002u32 as i32)?;
                    lease.heap=Some(unsafe{crate::native_resources::clone_image_heap_locked(parent)}?);
                    lease.offset=source.placement_offset;}
            }
        }
        if let Some(heap)=lease.heap{unsafe{crate::native_resources::image_heap_available_locked(heap)}?;}
        r[lease.index].operating=true;Ok(Some(p))
    });
    let pair=match pair{Ok(Some(p))=>p,Ok(None)=>return 0,Err(e)=>return e};
    let status=(||{
        if !lease.zero && pair.pending_mapping==0 {
            let heap=lease.heap.as_ref().expect("unstarted image placement pins its heap");
            let request=ImageShape{width:u64::from(pair.width),height:pair.height,format:pair.format,
                resource_type:pair.resource_type,depth_or_array:pair.depth_or_array,mip_levels:pair.mip_levels,
                sample_count:pair.sample_count,resource_flags:pair.resource_flags,linear_layout:u32::from(pair.row_pitch!=0),..ImageShape::default()}.request();
            let mut image=ImageResult::default();
            let status=unsafe{ql_dx12_native_image_create_placed_mips(pair.claim.adapter,heap.token,lease.offset,&request,pair.mip_levels,&mut image)};
            if status<0{return status;}
            with_registry(|r|{let p=&mut r[lease.index];p.pending_token=image.token;p.pending_parent=lease.heap.take();p.pending_mapping=lease.sequence;});
        }
        if !lease.zero{
        let token=with_registry(|r|r[lease.index].pending_token);
            let ready=unsafe{ql_dx12_native_image_ready(pair.claim.adapter,token)};
            if ready<0{return ready;}
            if ready==0 {
                // Copying a mapping must inherit the retained source image;
                // initialization would erase the physical producer contents.
                if lease.source.is_some(){return FAIL;}
                let mut result=TransferResult::default();
                let status=unsafe{ql_dx12_native_image_initialize(pair.claim.adapter,token,&mut result)};
                with_registry(|r|r[lease.index].pending_initialization=result.attempted!=0 && !initialization_observed(status,result));
                if !initialization_observed(status,result){return if status<0{status}else{FAIL};}
            }
        }
        let heap=with_registry(|r|r[lease.index].pending_parent);
        let mut accepted=0;
        let status=if lease.started{unsafe{ql_dx12_wddm_poll_reserved(pair.wddm_owner)}}else{
            let (allocation,offset,bytes)=if let Some(heap)=heap{(heap.allocation,lease.offset,heap.bytes)}else{(0,0,0)};
            unsafe{ql_dx12_wddm_map_reserved(pair.wddm_owner,allocation,offset,bytes,&mut accepted)}
        };
        if accepted!=0{lease.started=true;if lease.zero{with_registry(|r|r[lease.index].pending_mapping=lease.sequence);}}
        if status<0{return status;}
        if !lease.started{return FAIL;}
        // No image consumer can hold the old token at this service point.
        // The OS has acknowledged replacement before the old heap can retire.
        if pair.token!=0 {
            let status=unsafe{ql_dx12_native_image_destroy(pair.claim.adapter,pair.token)};
            if status<0{return status;}
        }
        let old=with_registry(|r|{
            let p=&mut r[lease.index];let old=p.placement_parent;
            p.token=p.pending_token;p.pending_token=0;p.placement_parent=p.pending_parent.take();p.pending_mapping=0;
            p.allocation_bytes=if lease.zero{0}else{p.heap_bytes};p.placement_offset=if lease.zero{0}else{lease.offset};p.pending_initialization=false;old
        });
        if let Some(old)=old{crate::native_resources::release_image_heap(old);}
        0
    })();
    with_registry(|r|r[lease.index].operating=false);
    status
}
/// Caller holds the policy lock and excludes a mutating mapping service.
#[allow(dead_code)]
pub(crate) unsafe fn placement_names_allocation_locked(lease:&ImagePlacementLease,allocation:u32)->bool{
    if let Some(l)=&lease.sparse{return unsafe{sparse_images::names_locked(l,allocation)};}
    if allocation==0{return false;}
    if lease.started{let p=unsafe{(*REGISTRY.0.get())[lease.index]};if [p.placement_parent,p.pending_parent].into_iter().flatten().any(|h|h.allocation==allocation){return true;}}
    if lease.zero{return false;}
    if lease.heap.is_some_and(|h|h.allocation==allocation){return true;}
    let pending=unsafe{(*REGISTRY.0.get())[lease.index]};
    assert!(pending.state==State::Live && pending.claim.resource_cookie==lease.cookie && pending.references!=0);
    if pending.pending_mapping==lease.sequence && pending.pending_parent.is_some_and(|h|h.allocation==allocation){return true;}
    if let Some((index,generation))=lease.source{
        let p=unsafe{(*REGISTRY.0.get())[index]};
        assert!(p.state==State::Live && p.claim.resource_cookie==generation && p.references!=0);
        return p.placement_parent.is_some_and(|h|h.allocation==allocation);
    }
    false
}
pub fn placement_pending(lease:&ImagePlacementLease)->bool{lease.sparse.as_ref().map_or(lease.started,sparse_images::pending)}
pub fn release_placement(mut lease:ImagePlacementLease){
    if let Some(l)=lease.sparse.take(){sparse_images::release(l);return;}
    if let Some(heap)=lease.heap{crate::native_resources::release_image_heap(heap);}
    with_registry(|r|{let p=&mut r[lease.index];assert!(p.state==State::Live && p.claim.resource_cookie==lease.cookie && p.mapping_references!=0);
        p.references-=1;p.mapping_references-=1;
        if let Some((index,generation))=lease.source && index!=lease.index{
            let source=&mut r[index];assert!(source.state==State::Live && source.claim.resource_cookie==generation && source.mapping_references!=0);
            source.references-=1;source.mapping_references-=1;
        }
    });
}

/// Classify a retained resource identity before routing image-specific barriers.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_is_image_resource(resource:usize,cookie:u64)->u32{
 with_registry(|r|r.iter().any(|p|p.state==State::Live && p.resource==resource && p.claim.resource_cookie==cookie)as u32)
}

#[cfg(test)]
mod rgb32_resolve_tests{
 use super::*;
 #[test]fn rgb32_float_resolve_accepts_typed_and_typeless_storage_but_not_integer_or_unspecified_typeless_formats(){
  for source in [5,6]{for destination in [5,6]{assert!(resolve_formats_compatible(source,destination,Some(6)));}}
  for source in [5,6,7,8]{for destination in [5,6,7,8]{for format in [5,7,8]{assert!(!resolve_formats_compatible(source,destination,Some(format)));}}}
  assert!(!resolve_formats_compatible(5,6,None));assert!(resolve_formats_compatible(6,6,None));assert!(!resolve_formats_compatible(6,2,Some(6)));
 }
}

#[cfg(test)] mod depth32_stencil_sampling_tests {
 use super::*;
 #[test] fn typeless_depth32_stencil_retains_both_planes_and_typed_view_contracts(){
  assert!(depth_resource_format(19));assert!(!supported_depth_format(19));
  assert_eq!(resource_plane_count(19),2);
  assert_eq!(image_subresource_parts(19,3,2,9),Some((0,1,1)));
  assert!(sampled_view_format(19,21));assert!(!sampled_view_format(20,21));
  assert!(attachment_view_format(19,20));assert!(!attachment_view_format(19,40));
  assert!(copy_resource_format_compatible(19,20));assert!(copy_resource_format_compatible(20,19));
  assert!(!copy_resource_format_compatible(19,39));
 }
}

#[cfg(test)] mod normalized_depth_sampling_tests {
 use super::*;
 #[test] fn normalized_depth_families_keep_exact_views_and_planes(){
  for (resource,srv,dsv,planes)in[(53,56,55,1),(44,46,45,2)]{
   assert!(depth_resource_format(resource));assert!(!supported_depth_format(resource));
   assert!(sampled_view_format(resource,srv));assert!(attachment_view_format(resource,dsv));
   assert!(!sampled_view_format(dsv,srv));assert!(!attachment_view_format(resource,40));
   assert_eq!(resource_plane_count(resource),planes);
   assert!(copy_resource_format_compatible(resource,dsv));assert!(copy_resource_format_compatible(dsv,resource));
  }
 }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_primary_image_shape(shape:*const ImageShape)->u32{u32::from(!shape.is_null() && unsafe{&*shape}.primary_shape())}

#[repr(C)]
#[derive(Default)]
pub struct PrimaryInfo {
    pub allocation:u32,pub shared_id:u32,pub width:u32,pub height:u32,
    pub pitch:u32,pub offset:u32,pub format:u32,pub reserved:u32,
}
/// The caller owns an initialized image lease for the entire runtime Escape.
pub fn primary_info(image:&ImageLease)->Result<PrimaryInfo,i32>{
    with_registry(|registry|{
        let p=&registry[image.index];
        if p.state!=State::Live || p.claim.resource_cookie!=image.resource_cookie || p.references==0 ||
            !p.primary || p.shared_id==0 || p.row_pitch==0 || p.row_pitch>u32::MAX as u64 ||
            p.linear_offset>u32::MAX as u64 || p.placement_parent.is_some() {return Err(INVALID);}
        let allocation=unsafe{ql_dx12_wddm_image_allocation(p.wddm_owner)};
        if allocation==0{return Err(INVALID);}
        let format=match p.format{28|29=>2,87|91=>1,_=>return Err(INVALID)};
        Ok(PrimaryInfo{allocation,shared_id:p.shared_id,width:p.width,height:p.height,
            pitch:p.row_pitch as u32,offset:p.linear_offset as u32,format,reserved:0})
    })
}

/// Returns whether this retained image was created on a scanout PRIMARY heap.
pub fn is_primary(image:&ImageLease)->bool{
    with_registry(|r|{
        let p=&r[image.index];
        p.state==State::Live && p.claim.resource_cookie==image.resource_cookie && p.references!=0 && p.primary
    })
}
/// Composition and Flip-model swapchain backbuffers may use any admitted native
/// image allocation, not only direct-scanout PRIMARY heaps.
pub fn present_allocation(image:&ImageLease)->Result<(u32,u32),i32>{
    with_registry(|r|{
        let p=&r[image.index];
        if p.state!=State::Live || p.claim.resource_cookie!=image.resource_cookie || p.references==0 || p.shared_id==0 || p.placement_parent.is_some(){return Err(INVALID);}
        let allocation=unsafe{ql_dx12_wddm_image_allocation(p.wddm_owner)};
        if allocation==0{return Err(INVALID);}Ok((allocation,p.shared_id))
    })
}
