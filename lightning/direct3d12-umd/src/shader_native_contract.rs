//! Module: lightning.direct3d12_umd.shader_native_contract
//! Purpose: Define a distinct raw R0 token/signature compiler ABI.
//! Created: 2026-10-24
//! Architecture: Native owners validate same-device empty roots and retain their
//! objects. Compiler snapshots tokens/signatures; no runtime or root pointer is
//! retained. The original full-container compiler ABI remains unchanged.
use super::shader_contract::{MAX_INPUT, STAGE_COMPUTE, STAGE_PIXEL, STAGE_VERTEX,STAGE_GEOMETRY,STAGE_HULL,STAGE_DOMAIN};
pub const NATIVE_VERSION: u32 = 4;
/// Per-resource texture coordinate masks in cached shader I/O, constant ranges, and DXIL routing.
pub const SEMANTICS_VERSION:u32=17;
/// The first two compiled-cache formats predate this metadata contract.
pub const COMPILED_CACHE_VERSION:u32=2+SEMANTICS_VERSION;
/// Physical auxiliary descriptor namespace; original root/plan indices stay unchanged.
pub const UAV_COUNTER_BINDING_BASE: u32 = 128;
// Signature entries name components; several entries may share one register.
pub const SIGNATURE_LIMIT: u32 = REGISTER_LIMIT * 4;
pub const TOKEN_MINIMUM: u32 = 2;
pub const TOKEN_LIMIT: u32 = (MAX_INPUT / core::mem::size_of::<u32>()) as u32;
pub const NATIVE_STAGE_MASK: u32 = (1 << STAGE_VERTEX) | (1 << STAGE_PIXEL) | (1 << STAGE_COMPUTE) | (1<<STAGE_GEOMETRY)|(1<<STAGE_HULL)|(1<<STAGE_DOMAIN);
pub const SYSTEM_NONE: u32 = 0;
pub const PIXEL_COLOR_REGISTER: u32 = 0;
pub const SYSTEM_POSITION: u32 = 1;
pub const SYSTEM_CLIP_DISTANCE:u32=2;
pub const SYSTEM_CULL_DISTANCE:u32=3;
pub const SYSTEM_LAYER: u32 = 4;
pub const SYSTEM_VIEWPORT: u32 = 5;
pub const FEATURE_VERTEX_LAYER: u32 = 1;
pub const FEATURE_VERTEX_INPUT: u32 = 2;
pub const SYSTEM_VERTEX_ID: u32 = 6;
pub const SYSTEM_INSTANCE_ID: u32 = 8;
pub const COMPONENT_UINT: u32 = 1;
pub const COMPONENT_FLOAT: u32 = 3;
pub const COMPONENT_SINT: u32 = 2;
pub const PRECISION_DEFAULT: u32 = 0;
pub const MASK_SCALAR: u32 = 1;
pub const MASK_VECTOR4: u32 = 15;
pub const REGISTER_LIMIT: u32 = 32;
pub const DECLARATION_INDIRECT: u32 = 1;
pub const DECLARATION_REGISTER_KIND: u32 = 2;
#[repr(C)]
#[derive(Clone, Copy, Default,PartialEq,Eq)]
pub struct NativeSignature {
    pub system_value: u32,
    pub register: u32,
    pub mask: u32,
    pub component_type: u32,
    pub minimum_precision: u32,
}
/// Ordinary IO keeps its legacy register class and optional per-lane classes.
/// A mixed register uses UINT as its canonical Vulkan variable class, matching
/// the pinned compiler. The high byte is unused by ordinary legacy entries.
pub fn io_lane_kind(entry:u32,lane:u32)->u32 {
    if mixed_builtin_io(entry){return (entry>>(4+lane*2))&3;}
    let kinds=entry>>24;
    if (entry>>16)&255!=0 || kinds==0 {(entry>>8)&3} else {(kinds>>(lane*2))&3}
}
fn merge_generic_io(entry:&mut u32,mask:u32,kind:u32,used:u32){
    let old=*entry;let combined=(old&15)|mask;let mut kinds=0;let mut uniform=0;
    for lane in 0..4 {
        if combined&(1<<lane)==0 {continue;}
        let value=if mask&(1<<lane)!=0 {kind} else {io_lane_kind(old,lane)};
        kinds|=value<<(2*lane);
        if uniform==0 {uniform=value;} else if uniform!=value {uniform=4;}
    }
    let (canonical,packed)=if uniform<=3 {(uniform,0)} else {(COMPONENT_UINT,kinds)};
    *entry=combined|(canonical<<8)|((((old>>12)&15)|(used&mask))<<12)|(packed<<24);
}
/// Mixed-system words use mask[0..4],four2-bit lane types[4..12],
/// used[12..16],and four4-bit system values[16..32]. At least two lanes
/// are present,so a type bit always occupies a position reserved by both
/// legacy formats. No struct,record size or legacy word changes are needed.
pub fn mixed_builtin_io(entry:u32)->bool {entry&0x0cf0!=0}
pub fn io_lane_system(entry:u32,lane:u32)->u32 {
    if mixed_builtin_io(entry){return (entry>>(16+lane*4))&15;}
    let system=(entry>>16)&255;
    if system==2 && entry&(1<<(24+lane))!=0 {3}else{system}
}
pub fn add_native_io(entry:&mut u32,system:u32,mask:u32,kind:u32,used:u32){
    let old=*entry;let combined=(old&15)|mask;let read=((old>>12)&15)|(used&mask);
    let mut kinds=[0;4];let mut systems=[0;4];
    for lane in 0..4 {if combined&(1<<lane)!=0{
        kinds[lane]=if mask&(1<<lane)!=0{kind}else{io_lane_kind(old,lane as u32)};
        systems[lane]=if mask&(1<<lane)!=0{system}else{io_lane_system(old,lane as u32)};
    }}
    if (0..4).all(|i|combined&(1<<i)==0 || systems[i]==0){
        *entry=0;for (lane,&kind) in kinds.iter().enumerate(){if combined&(1<<lane)!=0{merge_generic_io(entry,1<<lane,kind,read);}}return;
    }
    if (0..4).all(|i|combined&(1<<i)==0 || matches!(systems[i],2|3)){
        let mut cull=0;for (lane,&sys) in systems.iter().enumerate(){if sys==3{cull|=1<<lane;}}
        *entry=combined|(3<<8)|(read<<12)|(2<<16)|(cull<<24);return;
    }
    let first=(0..4).find(|&i|combined&(1<<i)!=0).unwrap();
    if (0..4).all(|i|combined&(1<<i)==0 || systems[i]==systems[first]){
        *entry=combined|(kinds[first]<<8)|(read<<12)|(systems[first]<<16);return;
    }
    let mut word=combined|(read<<12);for lane in 0..4{word|=kinds[lane]<<(4+lane*2);word|=systems[lane]<<(16+lane*4);}*entry=word;
}
pub fn add_generic_io(entry:&mut u32,mask:u32,kind:u32,used:u32){add_native_io(entry,0,mask,kind,used)}
pub fn valid_mixed_builtin_io(entry:u32)->bool {
    let mask=entry&15;let used=(entry>>12)&15;
    if !mixed_builtin_io(entry) || mask.count_ones()<2 || used==0 || used&!mask!=0{return false;}
    let mut systems=0u32;
    for lane in 0..4 {let kind=io_lane_kind(entry,lane);let sys=io_lane_system(entry,lane);
        if mask&(1<<lane)==0 {if kind!=0 || sys!=0{return false;}continue;}
        if !matches!(kind,1..=3) || sys>10{return false;}
        if sys!=0 && !matches!(sys,2|3){if systems&(1<<sys)!=0{return false;}systems|=1<<sys;}
    }true
}
pub fn generic_io_projection(entry:u32)->u32 {
    if !mixed_builtin_io(entry) && (entry>>16)&255==0{return entry;}
    let mut out=0;for lane in 0..4 {if entry&(1<<lane)!=0 && io_lane_system(entry,lane)==0{merge_generic_io(&mut out,1<<lane,io_lane_kind(entry,lane),(entry>>12)&15);}}out
}
pub fn valid_generic_io(entry:u32)->bool {
    let mask=entry&15;let used=(entry>>12)&15;let kind=(entry>>8)&3;
    if mask==0 || used==0 || used&!mask!=0 || !matches!(kind,1..=3) || entry&0x00ff_0cf0!=0 {return false;}
    if entry>>24==0 {return true;}
    let mut uniform=0;
    for lane in 0..4 {
        let value=io_lane_kind(entry,lane);
        if mask&(1<<lane)==0 {if value!=0{return false;}continue;}
        if !matches!(value,1..=3){return false;}
        if uniform==0 {uniform=value;} else if uniform!=value {uniform=4;}
    }
    kind==if uniform<=3 {uniform} else {COMPONENT_UINT}
}
pub fn generic_io_matches(producer:u32,consumer:u32)->bool {
    let read=(consumer>>12)&15;
    valid_generic_io(producer) && valid_generic_io(consumer) &&
        read&!((producer>>12)&15)==0 &&
        (0..4).all(|lane|read&(1<<lane)==0 || io_lane_kind(producer,lane)==io_lane_kind(consumer,lane))
}
/// Patch payloads retain their numeric class. Tessellation factors are floats;
/// ordinary user semantics may carry 32-bit unsigned,signed or float values.
pub fn valid_patch_signature(p:&NativeSignature)->bool {
    p.register<REGISTER_LIMIT && p.mask!=0 && p.mask<=15 &&
        p.minimum_precision==PRECISION_DEFAULT &&
        match p.system_value {
            SYSTEM_NONE=>matches!(p.component_type,COMPONENT_UINT|COMPONENT_SINT|COMPONENT_FLOAT),
            11..=22=>p.component_type==COMPONENT_FLOAT,
            _=>false,
        }
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NativeRequest {
    pub version: u32,
    pub bytes: u32,
    pub stage: u32,
    pub flags: u32,
    pub token_count: u32,
    pub input_count: u32,
    pub output_count: u32,
    pub reserved: u32,
    pub tokens: *const u32,
    pub inputs: *const NativeSignature,
    pub outputs: *const NativeSignature,
    pub patch_count:u32,
    pub patch_reserved:u32,
    pub patches:*const NativeSignature,
}
/// Inclusive register interval declared by the shader. Class uses the native
/// binding namespace: CBV2, SRV3, UAV4, sampler5. No runtime object is retained.
#[repr(C)]
#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
pub struct NativeDeclaredRange {
    pub resource_class:u32,pub space:u32,pub first:u32,pub last:u32,
}
#[repr(C)]
#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
pub struct NativeDeclaredSrv {pub range:NativeDeclaredRange,pub kind:u32}
#[repr(C)]
pub struct NativeAbi {
    pub version: u32,
    pub bytes: u32,
    pub stage_mask: u32,
    pub signature_limit: u32,
    pub token_limit: u32,
    pub input_limit: u32,
    pub output_limit: u32,
    pub semantics_version: u32,
    pub base_commit: [u8; 20],
    pub integration_patch_sha256: [u8; 32],
    pub alignment: u32,
}

pub const USE_INPUT_READ: u32 = 0;
pub const USE_OUTPUT_WRITE: u32 = 1;
pub const USE_OUTPUT_READ: u32 = 2;
pub const USE_INPUT_WRITE: u32 = 3;
pub const VECTOR_COMPONENTS: u32 = 4;
pub const SWIZZLE_COMPONENT_BITS: u32 = 2;
pub const SWIZZLE_COMPONENT_MASK: u32 = 3;

// Root-constant plan layouts remain versioned independently. NativeRequest
// ABI4 carries tessellation patch signatures; the full-container ABI1 is unchanged.
pub const FEATURE_ROOT_CONSTANTS: u32 = 4;
pub const ROOT_CONSTANT_LIMIT: usize = 64;
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct NativeConstantBinding {
    pub register: u32,
    pub space: u32,
    pub words: u32,
    pub visibility: u32,
    pub offset: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NativeConstantPlan {
    pub count: u32,
    pub words: u32,
    pub bindings: [NativeConstantBinding; ROOT_CONSTANT_LIMIT],
}
impl NativeConstantPlan {
    pub fn valid(&self) -> bool {
        if self.count as usize > ROOT_CONSTANT_LIMIT || self.words > 64 {
            return false;
        }
        let mut words = 0u32;
        for (i, p) in self.bindings[..self.count as usize].iter().enumerate() {
            if p.words == 0
                || p.words > 64
                || p.offset != words
                || !matches!(p.visibility, 0..=5)
            {
                return false;
            }
            let Some(end) = words.checked_add(p.words) else {
                return false;
            };
            if end > 64 {
                return false;
            }
            if self.bindings[..i].iter().any(|previous| {
                previous.register == p.register
                    && previous.space == p.space
                    && (previous.visibility == 0
                        || p.visibility == 0
                        || previous.visibility == p.visibility)
            }) {
                return false;
            }
            words = end;
        }
        words == self.words
            && self.bindings[self.count as usize..]
                .iter()
                .all(|p| *p == NativeConstantBinding::default())
    }
}

// Distinct additive binding protocol; the ABI2 request and feature4 constant
// plan stay frozen. Root CBVs carry no Windows/Vulkan address into compilation.
pub const FEATURE_ROOT_CBV: u32 = 8;
pub const FEATURE_ROOT_SRV: u32 = 16;
pub const FEATURE_ROOT_UAV: u32 = 32;
pub const BINDING_CONSTANTS: u32 = 1;
pub const BINDING_CBV: u32 = 2;
pub const BINDING_SRV: u32 = 3;
pub const BINDING_UAV: u32 = 4;
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct NativeResourceBinding {
    pub kind: u32,
    pub register: u32,
    pub space: u32,
    pub words: u32,
    pub visibility: u32,
    pub offset: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NativeBindingPlan {
    pub count: u32,
    pub words: u32,
    pub descriptors: u32,
    pub reserved: u32,
    pub bindings: [NativeResourceBinding; 64],
}
impl NativeBindingPlan {
    pub fn valid(&self) -> bool {
        self.valid_kinds(false, false, false, false, false)
    }
    pub fn valid_root_buffers(&self) -> bool {
        self.valid_kinds(true, false, false, false, false)
    }
    pub fn valid_storage_bindings(&self) -> bool {
        self.valid_kinds(true, true, false, false, false)
    }
    pub fn valid_tables(&self) -> bool {
        self.valid_kinds(true, true, true, false, false)
    }
    pub fn valid_sampled(&self) -> bool { self.valid_kinds(true, true, true, true, false) }
    pub fn valid_driver_resources(&self, sampled: bool) -> bool { self.bindings.iter().all(|p| !matches!(p.kind,BINDING_DESCRIPTOR_UAV|BINDING_UAV_ARRAY)) && self.valid_kinds(true, true, true, sampled, true) }
    pub fn valid_graphics_resources(&self)->bool {
        self.bindings[..self.count.min(64) as usize].iter().all(|p|matches!(p.kind,BINDING_CONSTANTS|BINDING_TABLE_CBV|BINDING_ROOT_UNIFORM|BINDING_DESCRIPTOR_SRV|BINDING_DESCRIPTOR_UAV|BINDING_SAMPLED_IMAGE|BINDING_SAMPLER|BINDING_IMAGE_ARRAY|BINDING_SAMPLER_ARRAY|BINDING_CBV_ARRAY|BINDING_UAV_ARRAY)) && self.valid_kinds(true,true,true,true,true)
    }
    pub fn valid_compute_resources(&self) -> bool {
        self.bindings[..self.count.min(64) as usize].iter().all(|p| matches!(p.kind,BINDING_CONSTANTS|BINDING_TABLE_CBV|BINDING_ROOT_UNIFORM|BINDING_DESCRIPTOR_SRV|BINDING_DESCRIPTOR_UAV|BINDING_SAMPLER)) && self.valid_kinds(true,true,true,true,true)
    }
    fn valid_kinds(&self, srv: bool, uav: bool, tables: bool, sampled: bool, root_uniforms: bool) -> bool {
        if self.count > 64 || self.words > 64 || self.descriptors > 32 || self.reserved != 0 {
            return false;
        }
        let descriptors = self.bindings[..self.count as usize]
            .iter()
            .filter(|p| {
                p.kind == BINDING_CBV
                    || (srv && p.kind == BINDING_SRV)
                    || (uav && p.kind == BINDING_UAV)
                    || (sampled && p.kind == BINDING_SAMPLED_IMAGE)
                    || (root_uniforms && matches!(p.kind, BINDING_ROOT_UNIFORM | BINDING_DESCRIPTOR_SRV | BINDING_DESCRIPTOR_UAV))
            })
            .count() as u32;
        if descriptors != self.descriptors {
            return false;
        }
        let mut words = 2 * descriptors;
        let mut descriptor = 0u32;
        for (i, p) in self.bindings[..self.count as usize].iter().enumerate() {
            if !matches!(p.visibility, 0..=5) {
                return false;
            }
            match p.kind {
                BINDING_CONSTANTS => {
                    if p.words == 0 || p.words > 64 || p.offset != words {
                        return false;
                    }
                    let Some(end) = words.checked_add(p.words) else {
                        return false;
                    };
                    if end > 64 {
                        return false;
                    }
                    words = end;
                }
                kind if kind == BINDING_CBV
                    || (srv && kind == BINDING_SRV)
                    || (uav && kind == BINDING_UAV) =>
                {
                    if p.words != 0 || p.offset != 2 * descriptor {
                        return false;
                    }
                    descriptor += 1;
                }
                BINDING_ROOT_UNIFORM | BINDING_DESCRIPTOR_SRV | BINDING_DESCRIPTOR_UAV if root_uniforms => {
                    if p.offset >= 64 || p.words != 2 * descriptor { return false; }
                    descriptor += 1;
                }
                BINDING_SAMPLED_IMAGE if sampled => {
                    if p.offset >= 64 || p.words != 2 * descriptor { return false; }
                    descriptor += 1;
                }
                BINDING_CBV_ARRAY if sampled && root_uniforms => {if p.offset>=64 || p.words==0 || p.words>14 || p.register.checked_add(p.words-1).is_none(){return false;}}
                BINDING_IMAGE_ARRAY|BINDING_SAMPLER_ARRAY|BINDING_UAV_ARRAY if sampled => {
                    let limit=if p.kind==BINDING_SAMPLER_ARRAY{16}else{128};
                    if p.offset>=64 || p.words==0 || p.words>limit || p.register.checked_add(p.words-1).is_none(){return false;}
                }
                BINDING_SAMPLER if sampled => {
                    if p.offset >= 64 || p.words != 0 { return false; }
                }
                BINDING_TABLE_CBV if tables => {
                    if p.words > 65535 || p.offset >= 64
                        || self.bindings[..i].iter().any(|previous|
                            previous.kind == BINDING_TABLE_CBV && previous.offset == p.offset)
                    {
                        return false;
                    }
                }
                _ => return false,
            }
            if (sampled || root_uniforms) && matches!(p.kind, BINDING_TABLE_CBV | BINDING_SAMPLED_IMAGE | BINDING_SAMPLER | BINDING_ROOT_UNIFORM | BINDING_DESCRIPTOR_SRV | BINDING_DESCRIPTOR_UAV | BINDING_IMAGE_ARRAY | BINDING_SAMPLER_ARRAY | BINDING_CBV_ARRAY | BINDING_UAV_ARRAY)
                && self.bindings[..i].iter().any(|previous|
                    matches!(previous.kind, BINDING_TABLE_CBV | BINDING_SAMPLED_IMAGE | BINDING_SAMPLER | BINDING_ROOT_UNIFORM | BINDING_DESCRIPTOR_SRV | BINDING_DESCRIPTOR_UAV | BINDING_IMAGE_ARRAY | BINDING_SAMPLER_ARRAY | BINDING_CBV_ARRAY | BINDING_UAV_ARRAY)
                        && previous.offset == p.offset)
            { return false; }
            if self.bindings[..i].iter().any(|previous| {
                fn class(kind:u32)->u32{match kind{BINDING_SRV|BINDING_SAMPLED_IMAGE|BINDING_DESCRIPTOR_SRV|BINDING_IMAGE_ARRAY=>3,BINDING_UAV|BINDING_DESCRIPTOR_UAV|BINDING_UAV_ARRAY=>4,BINDING_SAMPLER|BINDING_SAMPLER_ARRAY=>7,_=>2}}
                fn count(p:&NativeResourceBinding)->u32{if matches!(p.kind,BINDING_IMAGE_ARRAY|BINDING_SAMPLER_ARRAY|BINDING_CBV_ARRAY|BINDING_UAV_ARRAY){p.words}else{1}}
                class(previous.kind)==class(p.kind) && previous.space==p.space
                    && u64::from(previous.register)<u64::from(p.register)+u64::from(count(p))
                    && u64::from(p.register)<u64::from(previous.register)+u64::from(count(previous))
                    && (previous.visibility==0 || p.visibility==0 || previous.visibility==p.visibility)
            }) {
                return false;
            }
        }
        words == self.words
            // The UMD accounts for each table once at its D3D root index.
            // This flattened compiler plan contains one entry per register.
            && self.bindings[self.count as usize..]
                .iter()
                .all(|p| *p == NativeResourceBinding::default())
    }
}
pub const MAPPED_VERSION:u32=1;
#[repr(C)]
#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
pub struct NativeLogicalBinding {
    pub resource_class:u32,pub space:u32,pub register:u32,pub count:u32,
    pub binding:u32,pub first:u32,pub words:u32,
}
impl NativeLogicalBinding {
    pub fn valid(self,plan:&NativeBindingPlan)->bool{
        if self.count==0 || self.binding>=plan.count || u64::from(self.register)+u64::from(self.count)>1u64<<32{return false;}
        let p=plan.bindings[self.binding as usize];
        let class=match p.kind{BINDING_SRV|BINDING_DESCRIPTOR_SRV|BINDING_SAMPLED_IMAGE|BINDING_IMAGE_ARRAY=>3,BINDING_UAV|BINDING_DESCRIPTOR_UAV|BINDING_UAV_ARRAY=>4,BINDING_SAMPLER|BINDING_SAMPLER_ARRAY=>5,_=>2};
        if self.resource_class!=class{return false;}
        if p.kind==BINDING_CONSTANTS{return self.count==1 && self.words!=0 && self.first.checked_add(self.words).is_some_and(|end|end<=p.words);}
        if self.words!=0{return false;}
        if matches!(p.kind,BINDING_IMAGE_ARRAY|BINDING_CBV_ARRAY|BINDING_SAMPLER_ARRAY|BINDING_UAV_ARRAY){self.first.checked_add(self.count).is_some_and(|end|end<=p.words)}else{self.first==0 && self.count==1}
    }
}
#[repr(C)]
#[derive(Clone,Copy)]
pub struct NativeMappedPlan {
    pub version:u32,pub bytes:u32,pub logical_count:u32,pub reserved:u32,
    pub physical:NativeTablePlan,pub logical:*const NativeLogicalBinding,pub stream_output:*const NativeStreamOutputPlan,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NativeBindingRequirements {
    pub resource_bytes: [u32; 64],
}
impl Default for NativeBindingRequirements {
    fn default() -> Self {
        Self {
            resource_bytes: [0; 64],
        }
    }
}

// A distinct versioned additive protocol preserves every earlier binding plan.
pub const FEATURE_STRUCTURED_BUFFERS: u32 = 64;
pub const STRUCTURED_VERSION: u32 = 1;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NativeStructuredPlan {
    pub version: u32,
    pub bytes: u32,
    pub flags: u32,
    pub reserved: u32,
    pub bindings: NativeBindingPlan,
}
impl NativeStructuredPlan {
    pub fn valid(&self) -> bool {
        self.version == STRUCTURED_VERSION
            && self.bytes as usize == core::mem::size_of::<Self>()
            && self.flags == 0
            && self.reserved == 0
            && self.bindings.valid_storage_bindings()
    }
}

// A distinct entry/frame admits bounded true descriptor-backed CBV tables.
pub const FEATURE_DESCRIPTOR_TABLES: u32 = 128;
pub const BINDING_TABLE_CBV: u32 = 5;
pub const TABLE_VERSION: u32 = 1;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NativeTablePlan {
    pub version: u32,
    pub bytes: u32,
    pub flags: u32,
    pub reserved: u32,
    pub bindings: NativeBindingPlan,
}
impl NativeTablePlan {
    pub fn valid(&self) -> bool {
        self.version == TABLE_VERSION
            && self.bytes as usize == core::mem::size_of::<Self>()
            && self.flags == 0
            && self.reserved == 0
            && self.bindings.valid_tables()
    }
}

// Additive entry uses the exact version1 table/binding frame; original entries stay strict.
pub const FEATURE_PIXEL_ARITHMETIC: u32 = 256;

// Distinct optional entry extends pixel math; feature256 arithmetic stays frozen.
pub const FEATURE_PIXEL_MATH: u32 = 512;

// Destination saturation is a separate negotiated policy from math512.
pub const FEATURE_PIXEL_SATURATION: u32 = 1024;

// Distinct stage-interface result; every older request/frame/result stays frozen.
pub const FEATURE_STAGE_IO: u32 = 2048;
pub const IO_VERSION: u32 = 2;
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct NativeIoRequirements {
    pub version: u32,
    pub bytes: u32,
    pub resource_bytes: [u32; 64],
    // A distance register uses system2 and float lanes;bits24..27 select cull
    // lanes,remaining mask lanes are clip distances. This preserves shared
    // registers without changing the paired IO layout.
    pub inputs: [u32; 32],
    pub outputs: [u32; 32],
    pub patch_count:u32,
    pub patches:[NativeSignature;SIGNATURE_LIMIT as usize],
    pub tessellation:[u32;5],
}
impl Default for NativeIoRequirements {
    fn default() -> Self {
        Self {
            version: 0,
            bytes: 0,
            resource_bytes: [0; 64],
            inputs: [0; 32],
            outputs: [0; 32],
            patch_count:0,
            patches:[NativeSignature::default();SIGNATURE_LIMIT as usize],
            tessellation:[0;5],
        }
    }
}

// Vector reductions have distinct source-lane proofs from scalar output masks.
pub const FEATURE_PIXEL_DOT_PRODUCTS: u32 = 4096;

// Exact scalar/vector FLOAT source NEG/ABS/ABSNEG operand extension policy.
pub const FEATURE_PIXEL_SOURCE_MODIFIERS: u32 = 8192;

// Fragment-only standard/fine/coarse screen-space derivatives.
pub const FEATURE_PIXEL_DERIVATIVES: u32 = 16384;

// Original native PS output registers o0..o7, with decoded per-output writes.
pub const FEATURE_PIXEL_MULTI_OUTPUT: u32 = 32768;

// Structured native pixel selections with definite initialized lane proofs.
pub const FEATURE_PIXEL_CONTROL_FLOW: u32 = 65536;
/// Typed NaN-alpha discard, enabled only for alpha-to-coverage.
pub const FEATURE_PIXEL_COVERAGE_GUARD: u32 = 131072;
/// Verified actual vertex PointSize=1 builtin, preserving source IO metadata.
pub const FEATURE_VERTEX_POINT_SIZE: u32 = 262144;

// Separate native vertex arithmetic policy; all previous entries stay frozen.
pub const FEATURE_VERTEX_OPERATIONS: u32 = 524288;

// Structured native vertex selections with definite assignment at every merge.
pub const FEATURE_VERTEX_CONTROL_FLOW: u32 = 1048576;


// Descriptor-backed texture and sampler bindings use a separate entry point.
pub const FEATURE_SAMPLED_TEXTURES: u32 = 2097152;
pub const BINDING_SAMPLED_IMAGE: u32 = 6;
pub const BINDING_SAMPLER: u32 = 7;

pub const FEATURE_DRIVER_RESOURCES: u32 = 4194304;

/// A root CBV accessed through a bounded uniform descriptor; words reserves its original address pair.
pub const BINDING_ROOT_UNIFORM: u32 = 10;
pub const FEATURE_ROOT_UNIFORMS: u32 = 8388608;

pub const FEATURE_TEXEL_LOADS: u32 = 16777216;

pub const FEATURE_IMAGE_DIMENSIONS: u32 = 33554432;

/// Driver SRV: typed declarations select images; raw/structured declarations select bounded SSBOs.
pub const BINDING_DESCRIPTOR_SRV: u32 = 8;
pub const FEATURE_STORAGE_SRVS: u32 = 67108864;

pub const BINDING_DESCRIPTOR_UAV: u32 = 9;
pub const FEATURE_DRIVER_COMPUTE: u32 = 134217728;

pub const FEATURE_TYPED_BUFFERS: u32 = 268435456;
// Internal translated binding kinds, never admitted in caller binding plans.
pub const BINDING_TYPED_SRV: u32 = 11;
pub const BINDING_TYPED_UAV: u32 = 12;
// Fixed descriptor ranges carry their actual element count in words, no address push slots.
pub const BINDING_IMAGE_ARRAY:u32=14;
pub const BINDING_SAMPLER_ARRAY:u32=15;
pub const BINDING_CBV_ARRAY:u32=16;
// Internal resolved texture-UAV binding; public plans still use DESCRIPTOR_UAV.
pub const BINDING_STORAGE_IMAGE:u32=17;

pub const FEATURE_GRAPHICS_RESOURCES:u32=536870912;
pub const SYSTEM_FRONT_FACE:u32=9;

pub const FEATURE_COMPUTE_IMAGES:u32=1073741824;

pub const SYSTEM_PRIMITIVE_ID:u32=7;
pub const SYSTEM_SAMPLE_INDEX:u32=10;

// Stream-output layout is independent of the copied raw token frame.
pub const FEATURE_STREAM_OUTPUT:u32=1u32<<31;
#[repr(C)]
#[derive(Clone,Copy,Default)]
pub struct NativeStreamOutputElement {pub register:u32,pub mask:u32,pub slot:u32,pub stream:u32}
#[repr(C)]
#[derive(Clone,Copy,Default)]
pub struct NativeStreamOutputPlan {pub version:u32,pub bytes:u32,pub count:u32,pub rasterized_stream:u32,pub strides:[u32;4],pub elements:[NativeStreamOutputElement;32]}
impl NativeStreamOutputPlan {
 pub fn needs_component_lowering(&self)->bool{
  self.elements[..self.count.min(32) as usize].iter().enumerate().any(|(i,e)|e.stream!=0 || e.mask!=15 || e.register==u32::MAX || self.elements[..i].iter().any(|p|p.register==e.register))
 }
 pub fn valid(&self,outputs:&[NativeSignature])->bool{
  if self.version!=1 || self.bytes as usize!=core::mem::size_of::<Self>() || self.count==0 || self.count>32 || !matches!(self.rasterized_stream,0|u32::MAX){return false;}
  let mut slot_streams=[None;4];
  let mut used=[0u32;4];let mut captures=0;let mut captured_slots=0u32;
  for e in &self.elements[..self.count as usize]{
   if e.slot>=4 || e.stream>=4 || e.mask==0 || e.mask&!15!=0{return false;}
   if slot_streams[e.slot as usize].is_some_and(|stream|stream!=e.stream){return false;}slot_streams[e.slot as usize]=Some(e.stream);
   if e.register!=u32::MAX {if !outputs.iter().any(|p|p.register==e.register && e.mask&!p.mask==0){return false;}captures+=1;captured_slots|=1u32<<e.slot;}
   used[e.slot as usize]+=4*e.mask.count_ones();
  }
  captures!=0 && used.iter().sum::<u32>()<=512 && used.iter().zip(self.strides).enumerate().all(|(slot,(&bytes,stride))|if bytes==0{stride==0}else{stride>=bytes && stride<=512 && stride%4==0 && captured_slots&(1u32<<slot)!=0})
 }
}

// Translation-only kind for a finite raw/structured SRV descriptor array.
pub const BINDING_STORAGE_SRV_ARRAY:u32=18;
// Translation-only finite typed SRV array backed by real uniform texel views.
pub const BINDING_TYPED_SRV_ARRAY:u32=19;
// A mixed logical SRV array uses sampled images at binding N and readonly
// DWORD buffers at binding64+N. Application root indices remain unchanged.
pub const BINDING_MIXED_SRV_ARRAY:u32=20;
pub const SRV_BUFFER_BINDING_BASE:u32=64;
pub const SRV_TEXEL_BINDING_BASE:u32=192;
pub const UAV_TEXEL_BINDING_BASE:u32=64;
pub const DESCRIPTOR_WINDOW_COUNT:usize=256;
pub const SRV_LAYOUT_IMAGE:u16=1;
pub const SRV_LAYOUT_TEXEL:u16=2;
pub const UAV_LAYOUT_RAW:u16=3;
pub const UAV_LAYOUT_TEXEL:u16=4;
pub const UAV_LAYOUT_IMAGE:u16=5;
pub const RESOURCE_ROLE_MASK:u16=0x00ff;
pub const RESOURCE_ACCESS_READ:u16=0x0100;
pub const RESOURCE_ACCESS_WRITE:u16=0x0200;
pub const RESOURCE_ACCESS_ATOMIC:u16=0x0400;
pub const RESOURCE_ACCESS_MASK:u16=RESOURCE_ACCESS_READ|RESOURCE_ACCESS_WRITE|RESOURCE_ACCESS_ATOMIC;

// Additive result-owned declaration ranges. Legacy binding-wide metadata
// cannot represent a table with different buffer structures per element.
pub const SRV_LAYOUT_VERSION:u32=1;
pub const RESOURCE_LAYOUT_VERSION:u32=5;
pub const SRV_LAYOUT_LIMIT:usize=160;
#[repr(C)]
#[derive(Clone,Copy,Default,Debug,PartialEq,Eq)]
pub struct NativeSrvLayout {
    pub binding:u8,pub first:u8,pub count:u8,pub format:u8,
    pub stride:u16,pub reserved:u16,
}
impl NativeSrvLayout {
    pub const EMPTY:Self=Self{binding:0,first:0,count:0,format:0,stride:0,reserved:0};
    pub fn role(self)->u16{self.reserved&RESOURCE_ROLE_MASK}
    pub fn access(self)->u16{self.reserved&RESOURCE_ACCESS_MASK}
    pub fn is_uav(self)->bool{matches!(self.role(),UAV_LAYOUT_RAW|UAV_LAYOUT_TEXEL|UAV_LAYOUT_IMAGE)}
    pub fn is_image(self)->bool{matches!(self.role(),SRV_LAYOUT_IMAGE|UAV_LAYOUT_IMAGE)}
    pub fn valid(self)->bool {
        if self.count==0 || u16::from(self.first)+u16::from(self.count)>128 || self.reserved&!(RESOURCE_ROLE_MASK|RESOURCE_ACCESS_MASK)!=0 || (!self.is_uav() && self.access()!=0){return false;}
        match self.role(){
            SRV_LAYOUT_TEXEL=>u32::from(self.binding)>=SRV_TEXEL_BINDING_BASE && self.stride==0 && matches!(self.format,41|42|43),
            UAV_LAYOUT_TEXEL=>(64..128).contains(&self.binding) && self.stride==0 && matches!(self.format,41|42|43) && (self.access()&RESOURCE_ACCESS_ATOMIC==0 || matches!(self.format,42|43)),
            UAV_LAYOUT_IMAGE=>self.binding<64 && matches!(self.format,41|42|43)
                && self.stride>>8==match self.format{41=>3,42=>1,_=>2} && matches!(self.stride&255,1|2|3|0x11|0x12)
                && (self.access()&RESOURCE_ACCESS_ATOMIC==0 || matches!(self.format,42|43)),
            UAV_LAYOUT_RAW=>self.binding<64 && self.format==0 && (self.stride==0 || self.stride<=2048 && self.stride%4==0),
            SRV_LAYOUT_IMAGE=>self.binding<64 && self.format==0 && (self.stride==0 || matches!(self.stride>>8,1..=3) && matches!(self.stride&191,1|2|3|4|0x11|0x12|0x14|0x22|0x32)),
            0=>self.binding<128 && (self.stride==0 || self.stride<=2048 && self.stride%4==0) && matches!(self.format,0|41|42|43) && (self.format==0 || self.stride==0),
            _=>false,
        }
    }
    pub fn compatible_type(self,other:Self)->bool{
        self.role()==other.role() && self.format==other.format &&
        if self.role()==SRV_LAYOUT_IMAGE{self.stride&!64==other.stride&!64}else{self.stride==other.stride}
    }
}
#[repr(C)]
#[derive(Clone,Copy)]
pub struct NativeSrvLayouts {
    pub version:u32,pub bytes:u32,pub count:u32,pub reserved:u32,
    pub mixed:u64,pub strides:[u16;64],pub formats:[u16;64],
    pub ranges:[NativeSrvLayout;SRV_LAYOUT_LIMIT],
}
impl NativeSrvLayouts {
    pub const EMPTY:Self=Self{version:SRV_LAYOUT_VERSION,bytes:core::mem::size_of::<Self>() as u32,count:0,reserved:0,mixed:0,strides:[0;64],formats:[0;64],ranges:[NativeSrvLayout::EMPTY;SRV_LAYOUT_LIMIT]};
    pub fn valid(&self)->bool {matches!(self.version,SRV_LAYOUT_VERSION|RESOURCE_LAYOUT_VERSION) && (self.version==RESOURCE_LAYOUT_VERSION || self.ranges.iter().all(|r|r.role()<=SRV_LAYOUT_IMAGE && (r.role()!=SRV_LAYOUT_IMAGE || r.stride==0))) && self.bytes as usize==core::mem::size_of::<Self>() && self.reserved==0 && self.count as usize<=SRV_LAYOUT_LIMIT && self.ranges[..self.count.min(SRV_LAYOUT_LIMIT as u32) as usize].iter().all(|r|r.valid()) && self.ranges[self.count.min(SRV_LAYOUT_LIMIT as u32) as usize..].iter().all(|r|*r==NativeSrvLayout::EMPTY)}
}
impl Default for NativeSrvLayouts{fn default()->Self{Self::EMPTY}}

// Additive result-owned sampler requirements. Elements in one finite table
// may be ordinary or comparison samplers, independently across shader stages.
#[repr(C)]
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct NativeSamplerModes {
    pub version:u32,pub bytes:u32,pub reserved:[u32;2],
    pub ordinary:[u16;64],pub comparison:[u16;64],
}
impl NativeSamplerModes {
    pub const EMPTY:Self=Self{version:1,bytes:core::mem::size_of::<Self>() as u32,reserved:[0;2],ordinary:[0;64],comparison:[0;64]};
    pub fn valid(&self)->bool{self.version==1 && self.bytes as usize==core::mem::size_of::<Self>() && self.reserved==[0;2] && (0..64).all(|i|self.ordinary[i]&self.comparison[i]==0)}
    pub fn mode(&self,binding:usize,element:u32)->Option<bool>{
        if binding>=64 || element>=16{return None;}
        let bit=1u16<<element;
        if self.comparison[binding]&bit!=0{Some(true)}else if self.ordinary[binding]&bit!=0{Some(false)}else{None}
    }
    pub fn merge(&mut self,other:&Self)->bool{
        if (0..64).any(|i|(self.ordinary[i]&other.comparison[i])|(self.comparison[i]&other.ordinary[i])!=0){return false;}
        for i in 0..64{self.ordinary[i]|=other.ordinary[i];self.comparison[i]|=other.comparison[i];}true
    }
}

// Finite writable raw/structured buffer descriptor arrays; no address push slots.
pub const BINDING_UAV_ARRAY:u32=21;
// Translation-only image arrays retain their native finite UAV root plan.
pub const BINDING_STORAGE_IMAGE_ARRAY:u32=22;

#[cfg(test)]
mod patch_signature_types {
    use super::*;
    #[test]fn user_patches_preserve_unsigned_signed_and_float_component_classes(){
        for component_type in [COMPONENT_UINT,COMPONENT_SINT,COMPONENT_FLOAT]{
            assert!(valid_patch_signature(&NativeSignature{system_value:SYSTEM_NONE,register:7,mask:3,component_type,minimum_precision:PRECISION_DEFAULT}));
        }
    }
    #[test]fn tessellation_factors_keep_float_types_and_valid_signature_geometry(){
        let good=NativeSignature{system_value:17,register:3,mask:1,component_type:COMPONENT_FLOAT,minimum_precision:PRECISION_DEFAULT};
        assert!(valid_patch_signature(&good));
        for component_type in [0,COMPONENT_UINT,COMPONENT_SINT,4]{assert!(!valid_patch_signature(&NativeSignature{component_type,..good}));}
        for bad in [NativeSignature{register:32,..good},NativeSignature{mask:0,..good},NativeSignature{mask:16,..good},NativeSignature{system_value:23,..good},NativeSignature{minimum_precision:1,..good}]{assert!(!valid_patch_signature(&bad));}
    }
}

#[cfg(test)]
mod packed_io_tests {
    use super::*;
    #[test]fn mixed_packed_register_keeps_every_numeric_lane_and_used_mask(){
        let mut entry=0;for (mask,kind) in [(1,3),(2,1),(4,2),(8,3)]{add_generic_io(&mut entry,mask,kind,mask);}
        assert!(valid_generic_io(entry));assert_eq!((entry>>8)&3,COMPONENT_UINT);
        assert_eq!((0..4).map(|lane|io_lane_kind(entry,lane)).collect::<Vec<_>>(),[3,1,2,3]);
        assert_eq!(entry&15,15);assert_eq!((entry>>12)&15,15);
        assert!(!valid_generic_io(entry^(3<<24)));
    }
    #[test]fn same_class_packing_keeps_legacy_words_and_unread_components(){
        let mut entry=0;for (mask,used) in [(1,1),(6,2),(8,0)]{add_generic_io(&mut entry,mask,3,used);}
        assert_eq!(entry,15|(3<<8)|(3<<12));assert!(valid_generic_io(entry));
    }
    #[test]fn links_check_logical_lanes_independently_of_pipeline_local_storage_type(){
        let mut out=0;for (mask,kind) in [(1,3),(2,1),(4,2),(8,3)]{add_generic_io(&mut out,mask,kind,mask);}
        let input=(out&!0xf000)|(5<<12);assert!(generic_io_matches(out,input));
        assert!(!generic_io_matches(out,input^(3<<28))); // changes consumed signed z lane
        assert!(!generic_io_matches(out^(1<<12),input));
        assert!(generic_io_matches(out,1|(3<<8)|(1<<12))); // pipeline-local physical view performs the bitcast
        assert!(!valid_generic_io(out|(1<<4)));
    }
}

#[cfg(test)]
mod mixed_builtin_tests {
 use super::*;
 #[test]fn mixed_generated_and_user_lanes_roundtrip_in_every_disjoint_layout(){
  for a in 0..4 {for b in 0..4 {if a==b{continue;}for system in [7,9,10]{for kind in [1,2,3]{
   let mut entry=0;add_generic_io(&mut entry,1<<a,kind,1<<a);add_native_io(&mut entry,system,1<<b,1,1<<b);
   assert!(mixed_builtin_io(entry)&&valid_mixed_builtin_io(entry));assert_eq!(io_lane_system(entry,b),system);assert_eq!(io_lane_kind(entry,a),kind);
   let projected=generic_io_projection(entry);assert!(valid_generic_io(projected));assert_eq!(projected&15,1<<a);assert_eq!(io_lane_kind(projected,a),kind);
  }}}}
 }
 #[test]fn mixed_distance_words_preserve_clip_cull_identity_and_order_independently_of_users(){
  let mut entry=0;add_native_io(&mut entry,2,1,3,1);add_native_io(&mut entry,3,4,3,4);assert_eq!(entry,5|(3<<8)|(5<<12)|(2<<16)|(4<<24));
  add_generic_io(&mut entry,2,2,2);assert!(valid_mixed_builtin_io(entry));assert_eq!((0..3).map(|i|io_lane_system(entry,i)).collect::<std::vec::Vec<_>>(),[2,0,3]);assert_eq!(generic_io_projection(entry),2|(2<<8)|(2<<12));
 }
}

#[cfg(test)]
mod logical_mapping_tests {
    use super::*;
    fn plan(kind:u32,words:u32)->NativeBindingPlan{let mut p=NativeBindingPlan{count:1,words:0,descriptors:0,reserved:0,bindings:[NativeResourceBinding::default();64]};p.bindings[0]=NativeResourceBinding{kind,words,..NativeResourceBinding::default()};p}
    #[test]fn logical_namespaces_keep_full_uint_range_and_exact_physical_elements(){
        let p=plan(BINDING_IMAGE_ARRAY,128);let mut row=NativeLogicalBinding{resource_class:3,space:u32::MAX-32,register:u32::MAX,count:1,binding:0,first:127,words:0};assert!(row.valid(&p));row.count=2;assert!(!row.valid(&p));row.count=1;row.first=128;assert!(!row.valid(&p));row.first=127;row.binding=1;assert!(!row.valid(&p));row.binding=0;row.resource_class=4;assert!(!row.valid(&p));
    }
    #[test]fn each_resource_class_uses_its_actual_array_extent(){
        for (class,kind,count) in [(2,BINDING_CBV_ARRAY,14),(3,BINDING_IMAGE_ARRAY,128),(4,BINDING_UAV_ARRAY,8),(5,BINDING_SAMPLER_ARRAY,16)]{let p=plan(kind,count);let mut row=NativeLogicalBinding{resource_class:class,space:7,register:100,count:count-1,binding:0,first:1,words:0};assert!(row.valid(&p));row.count=count;assert!(!row.valid(&p));row.first=0;assert!(row.valid(&p));row.words=1;assert!(!row.valid(&p));}
    }
    #[test]fn root_constant_mapping_keeps_register_and_word_extents_separate(){
        let p=plan(BINDING_CONSTANTS,16);let mut row=NativeLogicalBinding{resource_class:2,space:3,register:2,count:1,binding:0,first:8,words:8};assert!(row.valid(&p));row.words=9;assert!(!row.valid(&p));row.words=8;row.count=2;assert!(!row.valid(&p));row.count=1;row.words=0;assert!(!row.valid(&p));
    }
}
