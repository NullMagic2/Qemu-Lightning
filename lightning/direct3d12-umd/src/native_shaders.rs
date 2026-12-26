//! Module: lightning.direct3d12_umd.native_shaders
//! Purpose: Own experimental empty root signatures and compiled native shaders.
//! Created: 2026-10-24
//! Architecture: Genuine WDK normalization stays in C. Typed Rust object leases
//! retain the actual selected device and empty layout through compilation and
//! shader lifetime. Pipeline construction borrows exact typed shader/root leases;
//! commands retain independent typed bindings; public native capabilities remain gated.
use crate::native_objects::{self, KIND_ROOT_SIGNATURE, KIND_SHADER};
use crate::shader_native_contract::{IO_VERSION, NativeIoRequirements, SRV_LAYOUT_LIMIT};
use core::cell::UnsafeCell;
use crate::native_objects::slots::Slots;

#[path="native_wide_roots.rs"]
pub mod wide_roots;
#[path="native_root_projection.rs"]
pub mod root_projection;
#[path="native_root_cache.rs"]
pub mod root_cache;
#[path="native_shader_cache.rs"]
pub mod shader_cache;

// Internal sampler packet: comparison nibble,anisotropy,ready flag,float bias.
fn sampler_binding_metadata(comparison:u32,max_anisotropy:u32,lod_bias:u32)->u64{
    (1u64<<31)|u64::from(comparison)|(u64::from(max_anisotropy)<<4)|(u64::from(lod_bias)<<32)
}
pub const BUNDLE_VERSION: u32 = 1;
pub const PIXEL_BUNDLE_VERSION: u32 = 1;
pub use crate::shader_contract::{STAGE_COMPUTE, STAGE_PIXEL, STAGE_VERTEX,STAGE_GEOMETRY,STAGE_HULL,STAGE_DOMAIN};
const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;
const E_FAIL: i32 = 0x8000_4005u32 as i32;
const NO_INTERFACE:i32=0x8000_4002u32 as i32;
const BUSY: i32 = 0x887A_000Au32 as i32;

unsafe extern "C" {
    fn ql_dx12_vk_shader_writes_coverage(handle:usize)->i32;
    fn ql_dx12_native_layout_create_descriptor_plan(
        adapter: usize,
        words: u32,
        descriptors: u32,
        mask: u64,
        vertex: u64,
        pixel: u64,
        compute: u64,
        geometry:u64,
        hull:u64,domain:u64,
        table_uav: u32,
        owner: *mut usize,
    ) -> i32;
    fn ql_dx12_policy_lock();
    fn ql_dx12_policy_unlock();
    fn ql_dx12_native_parent_status(adapter: usize) -> i32;
    fn ql_dx12_native_layout_create_plan(
        adapter: usize,
        words: u32,
        descriptors: u32,
        owner: *mut usize,
    ) -> i32;
    fn ql_dx12_vk_layout_destroy(owner: usize);
    fn ql_dx12_native_static_sampler_create(adapter:usize,plan:*const [u32;13],owner:*mut usize)->i32;
    fn ql_dx12_sampler_destroy(owner:usize);
    fn ql_dx12_native_compile_module(
        adapter: usize,
        request: usize,
        plan: *const RootPlan,
        logical:*const crate::shader_native_contract::NativeLogicalBinding,logical_count:u32,
        owner: *mut usize,
        resource_bytes: *mut u32,
        buffer_strides: *mut u16,
        io: *mut NativeIoRequirements,
        sampled: *mut u64,
        buffer_formats: *mut u16,
        stream_output:*const crate::shader_native_contract::NativeStreamOutputPlan,
        srv_layouts:*mut crate::shader_native_contract::NativeSrvLayouts,
        sampler_elements:*mut crate::shader_native_contract::NativeSamplerModes,
    ) -> i32;
    fn ql_dx12_vk_shader_destroy(owner: usize);
    fn ql_dx12_vk_layout_stage_remaps(owner:usize,maps:*const [root_projection::StageRemap;5])->i32;
    fn ql_dx12_vk_layout_stage_array_remaps(owner:usize,maps:*const [root_projection::StageArrayRemap;5])->i32;
    fn ql_dx12_native_layout_static_sampler_bank(owner:usize,count:u32,samplers:*const usize,stages:*const u32,metadata:*const u64)->i32;
    fn ql_dx12_native_restore_module(adapter:usize,data:*const u8,bytes:usize,owner:*mut usize)->i32;
    fn ql_dx12_vk_shader_execution_info(owner:usize,info:*mut u32)->i32;
    fn ql_dx12_vk_shader_cached_bindings(owner:usize,usage:*mut u64)->i32;
    fn ql_dx12_vk_shader_image_shapes(owner:usize,shapes:*mut u16)->i32;
    fn ql_dx12_vk_shader_shareable_srvs(owner:usize,keys:*mut [u16;64])->i32;
    fn ql_dx12_vk_shader_storage_shape_matches(owner:usize,binding:u32,shape:u16)->i32;
    fn ql_dx12_vk_shader_storage_image_info(owner:usize,mask:*mut u64,formats:*mut u16)->i32;
    fn ql_dx12_vk_shader_sampler_modes(owner:usize,modes:*mut u64)->i32;
    fn ql_dx12_vk_shader_counter_bindings(owner:usize,mask:*mut u64)->i32;
}

pub const ROOT_PARAMETER_LIMIT: usize = 64;
pub const ROOT_WORD_LIMIT: u32 = 64;
// D3D12 shader-resource read states;kept local for standalone ABI generation.
const SRV_NON_PIXEL_READ:u32=0x40;
const SRV_PIXEL_READ:u32=0x80;
pub const ROOT_DENY_VERTEX: u32 = 0x02;
pub const ROOT_DENY_PIXEL: u32 = 0x20;
pub const ROOT_DENY_GEOMETRY:u32=0x10;
pub const ROOT_DENY_HULL:u32=0x4;
pub const ROOT_DENY_DOMAIN:u32=0x8;
pub const SUPPORTED_ROOT_FLAGS: u32 = 0x7f; // IA, graphics stage deny flags and original stream-output enable.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct RootParameter {
    pub kind: u32,
    pub register: u32,
    pub space: u32,
    pub words: u32,
    pub visibility: u32,
    pub offset: u32,
}
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RootPlan {
    pub count: u32,
    pub words: u32,
    pub descriptors: u32,
    pub root_count: u32,
    pub parameters: [RootParameter; ROOT_PARAMETER_LIMIT],
    pub table_parameter: [u8; ROOT_PARAMETER_LIMIT],
    pub range_counts: [u16;ROOT_PARAMETER_LIMIT],
    pub static_samplers:[[u32;13];ROOT_PARAMETER_LIMIT],
}
fn register_class(kind: u32) -> u32 {
    match kind { 3 | 6 | 9 => 3, 4 | 7 | 13 => 4, 8 | 10 | 11 => 5, _ => 2 }
}
impl RootPlan {
    pub const fn empty() -> Self {
        Self {
            count: 0,
            words: 0,
            descriptors: 0,
            root_count: 0,
            table_parameter: [0; ROOT_PARAMETER_LIMIT],
            range_counts: [0;ROOT_PARAMETER_LIMIT],
            static_samplers:[[0;13];ROOT_PARAMETER_LIMIT],
            parameters: [RootParameter {
                kind: 0,
                register: 0,
                space: 0,
                words: 0,
                visibility: 0,
                offset: 0,
            }; ROOT_PARAMETER_LIMIT],
        }
    }
    pub fn valid(&self) -> bool {
        if self.count as usize > ROOT_PARAMETER_LIMIT
            || self.words > ROOT_WORD_LIMIT
            || self.descriptors > 32
            || self.root_count > self.count
        {
            return false;
        }
        let actual = self.parameters[..self.count as usize]
            .iter()
            .filter(|p| matches!(p.kind, 2 | 3 | 4 | 6 | 7))
            .count() as u32;
        if actual != self.descriptors {
            return false;
        }
        let mut words = 2 * actual;
        let mut descriptor = 0u32;
        for (index, p) in self.parameters[..self.count as usize].iter().enumerate() {
            let root = usize::from(self.table_parameter[index]);
            if index >= self.root_count as usize && !matches!(p.kind, 5..=13) {
                return false;
            }
            if matches!(p.kind, 5..=10|12|13) && (root >= self.root_count as usize || !matches!(self.parameters[root].kind, 5..=10|12|13)
                || (index < self.root_count as usize && root != index)
                || self.parameters[root].visibility != p.visibility
                || (matches!(self.parameters[root].kind,8|10) != matches!(p.kind,8|10))) {
                return false;
            }
            if !matches!(p.visibility, 0..=5) {
                return false;
            }
            match p.kind {
                1 => {
                    if p.words == 0 || p.words > ROOT_WORD_LIMIT || p.offset != words {
                        return false;
                    }
                    let Some(end) = words.checked_add(p.words) else {
                        return false;
                    };
                    if end > ROOT_WORD_LIMIT {
                        return false;
                    }
                    words = end;
                }
                2 | 3 | 4 => {
                    if p.words != 0 || p.offset != 2 * descriptor {
                        return false;
                    }
                    descriptor += 1;
                }
                6 | 7 => {
                    if p.offset != 2 * descriptor { return false; }
                    descriptor += 1;
                }
                9 | 10 | 12 | 13 => {
                    let count=u32::from(self.range_counts[index]);
                    if p.offset!=index as u32 || count==0 || count>if matches!(p.kind,9|13){128}else if p.kind==12{14}else{16} || (p.register.checked_add(count-1).is_none() || p.words.checked_add(count-1).is_none()){return false;}
                }
                11 => {if index<self.root_count as usize || p.words!=0 || p.offset!=index as u32{return false;}}
                5 | 8 => {
                    if p.offset != index as u32 {
                        return false;
                    }
                }
                _ => return false,
            }
            if !matches!(p.kind,9|10|12|13) && self.range_counts[index]!=0{return false;}
            if p.kind!=11 && self.static_samplers[index]!=[0;13]{return false;}
            if self.parameters[..index].iter().enumerate().any(|(previous_index,previous)| {
                register_class(previous.kind) == register_class(p.kind)
                    && u64::from(previous.register)<u64::from(p.register)+u64::from(self.range_counts[index].max(1))
                    && u64::from(p.register)<u64::from(previous.register)+u64::from(self.range_counts[previous_index].max(1))
                    && previous.space == p.space
                    && (previous.visibility == 0
                        || p.visibility == 0
                        || previous.visibility == p.visibility)
            }) {
                return false;
            }
        }
        words == self.words
            && self.range_counts[self.count as usize..].iter().all(|&n|n==0)
            && self.static_samplers[self.count as usize..].iter().all(|p|*p==[0;13])
            && self.parameters[self.count as usize..]
                .iter()
                .all(|p| *p == RootParameter::default())
    }
    fn valid_root(&self)->bool{
        self.valid() && self.parameters[..self.root_count as usize].iter().map(|p|match p.kind{1=>p.words,2..=4=>2,_=>1}).sum::<u32>()<=ROOT_WORD_LIMIT
    }

}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_root_plan_valid(plan: *const RootPlan) -> u8 {
    unsafe { (*plan).valid_root().into() }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Vacant,
    Creating,
    Live,
    Retiring,
}
#[derive(Clone, Copy)]
struct Root {
    state: State,
    device: usize,
    device_cookie: u64,
    storage: usize,
    cookie: u64,
    claim: u64,
    adapter: usize,
    owner: usize,
    flags: u32,
    plan: RootPlan,
    wide:wide_roots::Owned,
    static_samplers:[usize;64],
    references: u32,
}
impl Root {
    const fn vacant() -> Self {
        Self {
            state: State::Vacant,
            device: 0,
            device_cookie: 0,
            storage: 0,
            cookie: 0,
            claim: 0,
            adapter: 0,
            owner: 0,
            flags: 0,
            plan: RootPlan::empty(),
            wide:wide_roots::Owned::EMPTY,
            static_samplers:[0;64],
            references: 0,
        }
    }
}
#[derive(Clone, Copy)]
struct Shader {
    state: State,
    device: usize,
    device_cookie: u64,
    storage: usize,
    cookie: u64,
    claim: u64,
    root: usize,
    owner: usize,
    stage: u32,
    vertex_inputs: [u32; 32],
    io: NativeIoRequirements,
    resource_bytes: [u32; 64],
    buffer_strides: [u16; 64],
    buffer_formats: [u16;64],
    srv_layouts:crate::shader_native_contract::NativeSrvLayouts,
    sampler_elements:crate::shader_native_contract::NativeSamplerModes,
    image_shapes:[u16;64],
    shareable_srvs:[u16;64],
    storage_images:u64,
    counter_bindings:u64,
    comparison_samplers:u64,
    sampled: [u64; 6],
    stream_output_discard: bool,
    projection:root_projection::Owned,
    references: u32,
}
impl Shader {
    const fn vacant() -> Self {
        Self {
            state: State::Vacant,
            device: 0,
            device_cookie: 0,
            storage: 0,
            cookie: 0,
            claim: 0,
            root: 0,
            owner: 0,
            stage: 0,
            vertex_inputs: [0; 32],
            io: NativeIoRequirements {
                version: 0,
                bytes: 0,
                resource_bytes: [0; 64],
                inputs: [0; 32],
                outputs: [0; 32],
                patch_count:0,
                patches:[crate::shader_native_contract::NativeSignature{system_value:0,register:0,mask:0,component_type:0,minimum_precision:0};crate::shader_native_contract::SIGNATURE_LIMIT as usize],
                tessellation:[0;5],
            },
            resource_bytes: [0; 64],
            buffer_strides: [0; 64],
            buffer_formats: [0;64],
            srv_layouts:crate::shader_native_contract::NativeSrvLayouts::EMPTY,
            sampler_elements:crate::shader_native_contract::NativeSamplerModes::EMPTY,
            image_shapes:[0;64],shareable_srvs:[0;64],storage_images:0,counter_bindings:0,
            comparison_samplers:0,
            sampled: [0; 6],
            stream_output_discard: false,
            projection:root_projection::Owned::EMPTY,
            references: 0,
        }
    }
}
struct Registry {
    roots: Slots<Root>,
    shaders: Slots<Shader>,
}
impl Registry {
    const fn new() -> Self {
        Self {
            roots: Slots::new(),
            shaders: Slots::new(),
        }
    }
    fn root(
        &self,
        device: usize,
        device_cookie: u64,
        storage: usize,
        cookie: u64,
    ) -> Option<usize> {
        self.roots.iter().position(|slot| {
            slot.state == State::Live
                && slot.device == device
                && slot.device_cookie == device_cookie
                && slot.storage == storage
                && slot.cookie == cookie
        })
    }
}
struct Shared(UnsafeCell<Registry>);
// The same policy lock serializes this registry and the generic key registry.
// Calls into the generic registry, parent, compiler or Vulkan occur outside it.
unsafe impl Sync for Shared {}
static REGISTRY: Shared = Shared(UnsafeCell::new(Registry::new()));
fn with_registry<T>(operation: impl FnOnce(&mut Registry) -> T) -> T {
    unsafe {
        ql_dx12_policy_lock();
        let registry=&mut *REGISTRY.0.get();
        let result=operation(registry);
        registry.roots.release_empty(|slot|slot.state==State::Vacant);
        registry.shaders.release_empty(|slot|slot.state==State::Vacant);
        ql_dx12_policy_unlock();
        result
    }
}

/// The shim already validated the exact empty root descriptor. A common claim
/// pins the native context before actual layout construction and publication.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_root_create(
    device: usize,
    device_cookie: u64,
    storage: usize,
    output: *mut u64,
) -> i32 {
    unsafe { ql_dx12_native_root_create_flags(device, device_cookie, storage, 0, output) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_root_create_flags(
    device: usize,
    device_cookie: u64,
    storage: usize,
    flags: u32,
    output: *mut u64,
) -> i32 {
    unsafe {
        ql_dx12_native_root_create_plan(
            device,
            device_cookie,
            storage,
            flags,
            &RootPlan::empty(),
            output,
        )
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_root_create_plan(
    device: usize,
    device_cookie: u64,
    storage: usize,
    flags: u32,
    plan: *const RootPlan,
    output: *mut u64,
) -> i32 {
    if plan.is_null() {
        return E_INVALIDARG;
    }
    let plan = unsafe { plan.read() };
    if !plan.valid_root() {
        return E_INVALIDARG;
    }
    if flags & !SUPPORTED_ROOT_FLAGS != 0 {
        return E_INVALIDARG;
    }
    if output.is_null() {
        return E_INVALIDARG;
    }
    unsafe{create_root_impl(device,device_cookie,storage,flags,plan,wide_roots::Owned::EMPTY,output)}
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_wide_root_valid(roots:u32,count:u32,entries:*const wide_roots::Entry)->u8 {
    if entries.is_null() && count!=0{return 0;}
    let entries=if count==0{&[]}else{unsafe{core::slice::from_raw_parts(entries,count as usize)}};
    wide_roots::valid(roots,entries).into()
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_root_create_wide(device:usize,device_cookie:u64,storage:usize,flags:u32,roots:u32,count:u32,entries:*const wide_roots::Entry,output:*mut u64)->i32 {
    if entries.is_null() || output.is_null() || flags&!SUPPORTED_ROOT_FLAGS!=0{return E_INVALIDARG;}
    let entries=unsafe{core::slice::from_raw_parts(entries,count as usize)};
    let owned=match wide_roots::Owned::copy(roots,entries){Ok(owned)=>owned,Err(status)=>return status};
    unsafe{create_root_impl(device,device_cookie,storage,flags,RootPlan::empty(),owned,output)}
}
unsafe fn create_layout(adapter:usize,plan:&RootPlan,owner:*mut usize)->i32 {
    let mut mask = 0u64;
    let mut vertex = 0u64;
    let mut pixel = 0u64;
    let mut compute = 0u64;
    let mut geometry=0u64;let mut hull=0u64;let mut domain=0u64;
    for (i, p) in plan.parameters[..plan.count as usize].iter().enumerate() {
        if p.kind == 5 {
            let bit = 1u64 << i;
            mask |= bit;
            match p.visibility {
                0 => {
                    vertex |= bit;
                    pixel |= bit;
                    compute |= bit;geometry|=bit;hull|=bit;domain|=bit;
                }
                1 => vertex |= bit,
                5 => pixel |= bit,
                4 => geometry|=bit,
                2=>hull|=bit,
                3=>domain|=bit,
                _ => unreachable!(),
            }
        }
    }
    let table_uav = plan.parameters[..plan.count as usize].iter().any(|p| matches!(p.kind,7|13));
    unsafe {
        if mask == 0 && !table_uav {
            ql_dx12_native_layout_create_plan(adapter, plan.words, plan.descriptors, owner)
        } else {
            ql_dx12_native_layout_create_descriptor_plan(
                adapter,
                plan.words,
                plan.descriptors,
                mask,
                vertex,
                pixel,
                compute,
                geometry,
                hull,domain,
                u32::from(table_uav),
                owner,
            )
        }
    }
}

unsafe fn create_root_impl(device:usize,device_cookie:u64,storage:usize,flags:u32,plan:RootPlan,wide:wide_roots::Owned,output:*mut u64)->i32 {
    let index = with_registry(|registry| {
        let index=registry.roots.reserve(|slot|slot.state==State::Vacant,Root::vacant)?;
        registry.roots[index].state = State::Creating;
        Ok(index)
    });
    let index = match index {
        Ok(index) => index,
        Err(status) => {unsafe{wide.release()};return status;},
    };
    let claim = native_objects::claim_one(device, device_cookie, storage, KIND_ROOT_SIGNATURE);
    let (claim, adapter, cookie) = match claim {
        Ok(claim) => claim,
        Err(status) => {
            with_registry(|registry| registry.roots[index] = Root::vacant());
            unsafe{wide.release()};
            return status;
        }
    };
    let mut owner = 0;
    let mut status = unsafe { create_layout(adapter,&plan,&mut owner) };
    if status >= 0 && owner == 0 {
        status = E_FAIL;
    }
    let mut static_samplers=[0usize;64];
    if status>=0 {for i in 0..plan.count as usize {if plan.parameters[i].kind==11 {status=unsafe{ql_dx12_native_static_sampler_create(adapter,&plan.static_samplers[i],&mut static_samplers[i])};if status>=0&&static_samplers[i]==0{status=E_FAIL;}if status<0{break;}}}}
    if status>=0{status=unsafe{wide.initialize_samplers(adapter)};}
    if status >= 0 {
        status = native_objects::ql_dx12_native_external_child_publish(claim);
    }
    if status < 0 {
        for sampler in static_samplers {if sampler!=0{unsafe{ql_dx12_sampler_destroy(sampler)};}}
        if owner != 0 {
            unsafe { ql_dx12_vk_layout_destroy(owner) };
        }
        unsafe{wide.release()};
        let released = native_objects::ql_dx12_native_external_child_release(claim);
        assert!(released >= 0, "root claim retained until cleanup");
        with_registry(|registry| registry.roots[index] = Root::vacant());
        return status;
    }
    with_registry(|registry| {
        registry.roots[index] = Root {
            state: State::Live,
            device,
            device_cookie,
            storage,
            cookie,
            claim,
            adapter,
            owner,
            flags,
            plan,
            wide,
            static_samplers,
            references: 0,
        }
    });
    unsafe { output.write(cookie) };
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_root_retire(
    device: usize,
    device_cookie: u64,
    storage: usize,
    cookie: u64,
) -> i32 {
    let owned = with_registry(|registry| {
        let index = registry
            .root(device, device_cookie, storage, cookie)
            .ok_or(E_INVALIDARG)?;
        if registry.roots[index].references != 0 {
            return Err(BUSY);
        }
        registry.roots[index].state = State::Retiring;
        Ok((index, registry.roots[index]))
    });
    let (index, root) = match owned {
        Ok(owned) => owned,
        Err(status) => return status,
    };
    unsafe { ql_dx12_vk_layout_destroy(root.owner);root.wide.release(); };
    for sampler in root.static_samplers {if sampler!=0{unsafe{ql_dx12_sampler_destroy(sampler)};}}
    let released = native_objects::ql_dx12_native_external_child_release(root.claim);
    assert!(released >= 0, "retiring root owns claim");
    with_registry(|registry| registry.roots[index] = Root::vacant());
    0
}

/// Validate same-device typed root ownership while retaining it across the
/// selected-parent status query. Successful size calculation does not compile.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_shader_size(
    device: usize,
    device_cookie: u64,
    root: usize,
    root_cookie: u64,
    stage: u32,
) -> usize {
    if !matches!(stage, STAGE_VERTEX | STAGE_PIXEL | STAGE_COMPUTE | STAGE_GEOMETRY | STAGE_HULL | STAGE_DOMAIN) {
        return 0;
    }
    let owned = with_registry(|registry| {
        let index = registry.root(device, device_cookie, root, root_cookie)?;
        registry.roots[index].references = registry.roots[index].references.checked_add(1)?;
        Some((index, registry.roots[index].adapter))
    });
    let Some((index, adapter)) = owned else {
        return 0;
    };
    let status = unsafe { ql_dx12_native_parent_status(adapter) };
    with_registry(|registry| registry.roots[index].references -= 1);
    if status < 0 {
        0
    } else {
        native_objects::STORAGE_BYTES
    }
}

/// A typed root reference starts before compilation and transfers to successful
/// shader ownership. The compiler receives immutable copied normalization only;
/// its SPIR-V is copied into a real selected-device module before publication.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_shader_create(
    device: usize,
    device_cookie: u64,
    root: usize,
    root_cookie: u64,
    storage: usize,
    stage: u32,
    request: usize,
    vertex_inputs: *const u32,
    output: *mut u64,
) -> i32 {
    unsafe{create_shader_impl(device,device_cookie,root,root_cookie,storage,stage,request,vertex_inputs,output,None,None)}
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_shader_create_stream_output(device:usize,device_cookie:u64,root:usize,root_cookie:u64,storage:usize,request:usize,plan:*const crate::shader_native_contract::NativeStreamOutputPlan,output:*mut u64)->i32{
 if plan.is_null(){return E_INVALIDARG;}let plan=unsafe{plan.read_unaligned()};
 unsafe{create_shader_impl(device,device_cookie,root,root_cookie,storage,STAGE_GEOMETRY,request,[0u32;32].as_ptr(),output,Some(plan),None)}
}
unsafe fn create_shader_impl(device:usize,device_cookie:u64,root:usize,root_cookie:u64,storage:usize,stage:u32,request:usize,vertex_inputs:*const u32,output:*mut u64,stream_output:Option<crate::shader_native_contract::NativeStreamOutputPlan>,restored:Option<(&shader_cache::Metadata,*const u8,usize)>)->i32{
    if output.is_null()
        || (request == 0 && restored.is_none())
        || !matches!(stage, STAGE_VERTEX | STAGE_PIXEL | STAGE_COMPUTE | STAGE_GEOMETRY | STAGE_HULL | STAGE_DOMAIN)
    {
        return E_INVALIDARG;
    }
    if vertex_inputs.is_null() {
        return E_INVALIDARG;
    }
    let mut vertex_inputs = unsafe { vertex_inputs.cast::<[u32; 32]>().read() };
    if vertex_inputs.iter().any(|value| {
        *value != 0
            && (!matches!(value >> 8, 1 | 2 | 3)
                || !matches!(value & 0xff, 1 | 3 | 7 | 15)
                || value & !0x3ff != 0)
    }) || (stage != STAGE_VERTEX && vertex_inputs != [0; 32])
    {
        return E_INVALIDARG;
    }
    let stream_output_enabled=stream_output.is_some() || restored.is_some_and(|(m,_,_)|m.stream_output);
    let owned = with_registry(|registry| {
        let root = registry
            .root(device, device_cookie, root, root_cookie)
            .ok_or(E_INVALIDARG)?;
        if stream_output_enabled && registry.roots[root].flags&0x40==0{return Err(E_INVALIDARG);}
        let index=registry.shaders.reserve(|slot|slot.state==State::Vacant,Shader::vacant)?;
        let references = registry.roots[root].references.checked_add(1).ok_or(BUSY)?;
        registry.roots[root].references = references;
        registry.shaders[index].state = State::Creating;
        let denied=match stage {
            STAGE_VERTEX=>registry.roots[root].flags&ROOT_DENY_VERTEX!=0,
            STAGE_PIXEL=>registry.roots[root].flags&ROOT_DENY_PIXEL!=0,
            STAGE_GEOMETRY=>registry.roots[root].flags&ROOT_DENY_GEOMETRY!=0,
            STAGE_HULL=>registry.roots[root].flags&ROOT_DENY_HULL!=0,
            STAGE_DOMAIN=>registry.roots[root].flags&ROOT_DENY_DOMAIN!=0,
            _=>false,
        };
        Ok((index,root,registry.roots[root].adapter,
            if denied{RootPlan::empty()}else{registry.roots[root].plan},
            if denied{wide_roots::Owned::EMPTY}else{registry.roots[root].wide}))
    });
    let (index, root, adapter, mut plan, wide) = match owned {
        Ok(owned) => owned,
        Err(status) => return status,
    };
    // The root reference pins all immutable entries while allocating/sorting
    // outside the registry lock. Only a successful shader adopts this mapping.
    let projection=if wide.address!=0 {
        let projected=if let Some((metadata,_,_))=restored.filter(|(m,_,_)|m.projection.is_some()){root_projection::Owned::restore_mapped(&wide,stage,metadata.plan,metadata.projection.unwrap())}else if restored.is_some() || root_projection::Owned::maps_request(request){root_projection::Owned::build_active(&wide,stage,request,restored.map(|(m,_,_)|&m.plan))}else{match root_projection::Owned::build(&wide,stage){
            Err(NO_INTERFACE)=>root_projection::Owned::build_active(&wide,stage,request,restored.map(|(metadata,_,_)|&metadata.plan)),
            result=>result,
        }};
        match projected{
            Ok(projection)=>{plan=projection.plan;projection},
            Err(status)=>{with_registry(|registry|{registry.shaders[index]=Shader::vacant();registry.roots[root].references-=1;});return status;}
        }
    }else{root_projection::Owned::EMPTY};
    if restored.is_some_and(|(metadata,_,_)|metadata.plan!=plan){
        unsafe{projection.release()};with_registry(|registry|{registry.shaders[index]=Shader::vacant();registry.roots[root].references-=1;});return E_INVALIDARG;
    }
    let claim = native_objects::claim_one(device, device_cookie, storage, KIND_SHADER);
    let (claim, claim_adapter, cookie) = match claim {
        Ok(claim) => claim,
        Err(status) => {
            unsafe{projection.release()};
            with_registry(|registry| {
                registry.shaders[index] = Shader::vacant();
                registry.roots[root].references -= 1;
            });
            return status;
        }
    };
    assert_eq!(
        adapter, claim_adapter,
        "same native device owns root and shader"
    );
    let mut owner = 0;
    let mut buffer_strides = [0u16; 64];
    let mut buffer_formats = [0u16;64];
    let mut srv_layouts=crate::shader_native_contract::NativeSrvLayouts::EMPTY;
    let mut image_shapes=[0u16;64];let mut shareable_srvs=[0;64];
    let mut sampler_modes=[0u64;2];
    let mut sampler_elements=crate::shader_native_contract::NativeSamplerModes::EMPTY;
    let mut storage_images=0;let mut counter_bindings=0;let mut storage_formats=[0u16;64];
    let mut resource_bytes = [0u32; 64];
    let mut io = NativeIoRequirements::default();
    let mut sampled = [0u64; 6];
    let mut status=if let Some((metadata,data,bytes))=restored{
        resource_bytes=metadata.resource_bytes;buffer_strides=metadata.strides;buffer_formats=metadata.formats;io=metadata.io;sampled=metadata.sampled;srv_layouts=metadata.srv_layouts;sampler_elements=metadata.sampler_elements;
        let mut status=unsafe{ql_dx12_native_restore_module(adapter,data,bytes,&mut owner)};
        if status>=0{
            let mut info=[0;2];let mut bindings=[0;6];status=unsafe{ql_dx12_vk_shader_execution_info(owner,info.as_mut_ptr())};
            if status>=0{status=unsafe{ql_dx12_vk_shader_cached_bindings(owner,bindings.as_mut_ptr())};}
            if status>=0 && (info[0]>5 || [STAGE_VERTEX,STAGE_HULL,STAGE_DOMAIN,STAGE_GEOMETRY,STAGE_PIXEL,STAGE_COMPUTE][info[0] as usize]!=stage || info[1]!=(metadata.stream_output as u32 | ((metadata.discard as u32)<<1)) || bindings!=sampled){status=E_INVALIDARG;}
        }status
    }else{projection.with_logical(&wide,|logical,logical_count|unsafe {
        ql_dx12_native_compile_module(
            adapter,
            request,
            &plan,
            logical,logical_count,
            &mut owner,
            resource_bytes.as_mut_ptr(),
            buffer_strides.as_mut_ptr(),
            &mut io,
            sampled.as_mut_ptr(),
            buffer_formats.as_mut_ptr(),
            stream_output.as_ref().map_or(core::ptr::null(),|plan|plan),
            &mut srv_layouts,
            &mut sampler_elements,
        )
    })};
    if status>=0 {
        if !srv_layouts.valid(){status=E_FAIL;}
        for record in &srv_layouts.ranges[..srv_layouts.count.min(SRV_LAYOUT_LIMIT as u32) as usize]{
            let index=usize::from(record.binding)%64;
            let image=record.role()==crate::shader_native_contract::SRV_LAYOUT_IMAGE;
            let mixed=sampled[0]&sampled[3]&(1u64<<index)!=0;
            let texel=record.role()==crate::shader_native_contract::SRV_LAYOUT_TEXEL;
            if index>=plan.count as usize {status=E_FAIL;continue;}
            let count=if matches!(plan.parameters[index].kind,9|13){u32::from(plan.range_counts[index])}else{1};
            if u32::from(record.first)+u32::from(record.count)>count
                || if record.role()==crate::shader_native_contract::UAV_LAYOUT_IMAGE{!matches!(plan.parameters[index].kind,7|13)}
                   else if record.is_uav(){!(matches!(plan.parameters[index].kind,7|13) || (plan.parameters[index].kind==4 && record.role()==crate::shader_native_contract::UAV_LAYOUT_RAW)) || sampled[4]&(1u64<<index)==0}
                   else{plan.parameters[index].kind!=9 || if image{record.binding>=64 || sampled[0]&(1u64<<index)==0}else{sampled[3]&(1u64<<index)==0 || (!texel && mixed && record.binding<64)}}{status=E_FAIL;}
        }
        for index in 0..plan.count as usize {
            if ((plan.parameters[index].kind==9 && sampled[3]&(1u64<<index)!=0) || (plan.parameters[index].kind==13 && sampled[4]&(1u64<<index)!=0))
                && !srv_layouts.ranges[..srv_layouts.count.min(SRV_LAYOUT_LIMIT as u32) as usize].iter().any(|r|r.binding as usize%64==index && r.role()!=crate::shader_native_contract::SRV_LAYOUT_IMAGE){status=NO_INTERFACE;}
        }
    }
    if status>=0{status=unsafe{ql_dx12_vk_shader_image_shapes(owner,image_shapes.as_mut_ptr())};}
    if status>=0{status=unsafe{ql_dx12_vk_shader_shareable_srvs(owner,&mut shareable_srvs)};}
    if status>=0{status=unsafe{ql_dx12_vk_shader_storage_image_info(owner,&mut storage_images,storage_formats.as_mut_ptr())};if status>=0{for i in 0..64{if storage_formats[i]!=0{if buffer_formats[i]!=0 && (restored.is_none() || buffer_formats[i]!=storage_formats[i]){status=E_FAIL;}buffer_formats[i]=storage_formats[i];}}}}
    if status>=0{status=unsafe{ql_dx12_vk_shader_sampler_modes(owner,sampler_modes.as_mut_ptr())};}
    if status>=0{status=unsafe{ql_dx12_vk_shader_counter_bindings(owner,&mut counter_bindings)};}
    if status>=0 && (counter_bindings&!sampled[4]!=0 || (0..64).any(|i|counter_bindings&(1u64<<i)!=0 && (i>=plan.count as usize || !matches!(plan.parameters[i].kind,7|13) || (buffer_strides[i]==0 && !srv_layouts.ranges[..srv_layouts.count as usize].iter().any(|r|r.binding as usize==i && r.role()==crate::shader_native_contract::UAV_LAYOUT_RAW && r.stride!=0)) || buffer_formats[i]!=0))){status=E_FAIL;}
    if status>=0{
        // Old paired compilers only provide binding-wide SPIR-V modes. Preserve
        // that path for single-mode bindings, without guessing mixed elements.
        if sampler_elements.version==0{
            sampler_elements=crate::shader_native_contract::NativeSamplerModes::EMPTY;
            if sampler_modes[0]&sampler_modes[1]!=0{status=NO_INTERFACE;}
            for i in 0..plan.count as usize{
                let count=if plan.parameters[i].kind==10{u32::from(plan.range_counts[i])}else{1};
                if (sampler_modes[0]|sampler_modes[1])&(1u64<<i)!=0{
                    if count==0 || count>16{status=NO_INTERFACE;continue;}
                    let mask=((1u32<<count)-1) as u16;
                    if sampler_modes[0]&(1u64<<i)!=0{sampler_elements.comparison[i]=mask;}else{sampler_elements.ordinary[i]=mask;}
                }
            }
        }
        if !sampler_elements.valid(){status=E_FAIL;}
        for i in 0..64{
            let ordinary=sampler_elements.ordinary[i];let comparison=sampler_elements.comparison[i];
            if ordinary|comparison!=0{
                let count=if i<plan.count as usize && plan.parameters[i].kind==10{u32::from(plan.range_counts[i])}else{1};
                if i>=plan.count as usize || !matches!(plan.parameters[i].kind,8|10|11) || count==0 || count>16 || u32::from(ordinary|comparison)>>count!=0 || sampled[1]&(1u64<<i)==0{status=E_FAIL;}
            }
            if sampler_modes[0]&(1u64<<i)!=0 && comparison==0 || sampler_modes[1]&(1u64<<i)!=0 && ordinary==0{status=NO_INTERFACE;}
        }
    }
    if status>=0 && (0..64).any(|i|sampled[0]&(1u64<<i)!=0 && !(matches!(image_shapes[i]>>8,1..=3) && matches!(image_shapes[i]&191,1|2|3|4|0x11|0x12|0x14|0x22|0x32))){status=NO_INTERFACE;}
    if status >= 0
        && resource_bytes.iter().enumerate().any(|(i, bytes)| {
            *bytes != 0
                && (i >= plan.count as usize
                    || !matches!(plan.parameters[i].kind, 2..=7|9|12|13)
                    || *bytes > 65536
                    || *bytes % 4 != 0)
        })
    {
        status = E_FAIL;
    }
    if status >= 0 && ((sampled[3] & (sampled[1]|sampled[2])) != 0 || ((sampled[0] | sampled[1]) & sampled[2]) != 0 || sampled[0] & sampled[1] != 0 || (0..64).any(|i| {
        let bit = 1u64 << i;
        (sampled[0] & bit != 0 && (i >= plan.count as usize || !matches!(plan.parameters[i].kind,6|9) || (resource_bytes[i] != 0 && !(plan.parameters[i].kind==9 && sampled[3]&bit!=0 && srv_layouts.mixed&bit!=0))))
            || (sampled[1] & bit != 0 && (i >= plan.count as usize || !matches!(plan.parameters[i].kind,8|10|11) || resource_bytes[i] != 0))
            || (sampled[2] & bit != 0 && (i >= plan.count as usize || !matches!(plan.parameters[i].kind,2|12) || resource_bytes[i] == 0))
            || (sampled[3] & bit != 0 && (i >= plan.count as usize || !matches!(plan.parameters[i].kind, 3 | 6 |9) || resource_bytes[i] == 0))
    })) { status = E_FAIL; }
    if status >= 0 && (sampled[4] & (sampled[0]|sampled[1]|sampled[2]|sampled[3]) != 0
        || sampled[5] & !(sampled[0]|sampled[1]|sampled[3]|sampled[4]|storage_images) != 0
        || (!matches!(stage,STAGE_VERTEX|STAGE_PIXEL|STAGE_COMPUTE|STAGE_GEOMETRY|STAGE_HULL|STAGE_DOMAIN) && (sampled[4]|sampled[5]) != 0)
        || (0..64).any(|i| sampled[4] & (1u64<<i) != 0 && (i >= plan.count as usize || !matches!(plan.parameters[i].kind,4|7|13) || resource_bytes[i] == 0))) { status=E_FAIL; }
    if status>=0 && (storage_images & sampled[..5].iter().fold(0u64,|mask,&v|mask|v)!=0 || (0..64).any(|i|storage_images&(1u64<<i)!=0 && (i>=plan.count as usize || !matches!(plan.parameters[i].kind,7|13) || resource_bytes[i]!=0 || !srv_layouts.ranges[..srv_layouts.count.min(SRV_LAYOUT_LIMIT as u32) as usize].iter().any(|r|r.role()==crate::shader_native_contract::UAV_LAYOUT_IMAGE && r.binding as usize==i)))){status=E_FAIL;}
    if status>=0 && srv_layouts.ranges[..srv_layouts.count.min(SRV_LAYOUT_LIMIT as u32) as usize].iter().any(|r|r.role()==crate::shader_native_contract::UAV_LAYOUT_IMAGE && (storage_images&(1u64<<r.binding)==0 || unsafe{ql_dx12_vk_shader_storage_shape_matches(owner,u32::from(r.binding),r.stride)}==0)){status=E_FAIL;}
    if status >= 0 && buffer_formats.iter().enumerate().any(|(i,&format)| format != 0 &&
        (!matches!(stage,STAGE_VERTEX|STAGE_PIXEL|STAGE_COMPUTE|STAGE_GEOMETRY|STAGE_HULL|STAGE_DOMAIN) || !matches!(format,41|42|43) || i>=plan.count as usize || !matches!(plan.parameters[i].kind,6|7|9|13) || buffer_strides[i]!=0)) { status=E_FAIL; }
    if status >= 0 && !valid_stage_io(stage, &io, &resource_bytes) {
        status = E_FAIL;
    }
    if status >= 0 && io.version == IO_VERSION && stage == STAGE_VERTEX {
        vertex_inputs = [0; 32];
        for (index, entry) in io.inputs.iter().enumerate() {
            let used = (entry >> 12) & 15;
            if used != 0 && (entry >> 16) & 255 == 0 {
                let mask = (1u32 << (32 - used.leading_zeros())) - 1;
                vertex_inputs[index] = (((entry >> 8) & 3) << 8) | mask;
            }
        }
    }
    if status >= 0 && owner == 0 {
        status = E_FAIL;
    }
    let shader=Shader {
            state: State::Live,
            device,
            device_cookie,
            storage,
            cookie,
            claim,
            root,
            owner,
            stage,
            vertex_inputs,
            io,
            resource_bytes,
            buffer_strides,
            buffer_formats,
            srv_layouts,
            sampler_elements,
            image_shapes,shareable_srvs,storage_images,counter_bindings,
            comparison_samplers:sampler_modes[0],
            sampled,
            stream_output_discard: restored.map_or_else(||stream_output.is_some_and(|p|p.rasterized_stream==u32::MAX),|(m,_,_)|m.discard),
            projection,
            references: 0,
        };
    if status>=0 && restored.is_none(){status=shader_cache::Metadata::from_shader(&shader,plan,stream_output_enabled,if shader.projection.mapped{Some(root_projection::Projection::Live{origins:shader.projection.origins(),entries:wide.entries()})}else{None}).attach(owner);}
    if status >= 0 {
        status = native_objects::ql_dx12_native_external_child_publish(claim);
    }
    if status < 0 {
        if owner != 0 {
            unsafe { ql_dx12_vk_shader_destroy(owner) };
        }
        unsafe{projection.release()};
        let released = native_objects::ql_dx12_native_external_child_release(claim);
        assert!(released >= 0, "shader claim retained until cleanup");
        with_registry(|registry| {
            registry.shaders[index] = Shader::vacant();
            registry.roots[root].references -= 1;
        });
        return status;
    }
    with_registry(|registry|registry.shaders[index]=shader);
    unsafe { output.write(cookie) };
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_shader_retire(
    device: usize,
    device_cookie: u64,
    storage: usize,
    cookie: u64,
) -> i32 {
    let owned = with_registry(|registry| {
        let index = registry
            .shaders
            .iter()
            .position(|slot| {
                slot.state == State::Live
                    && slot.device == device
                    && slot.device_cookie == device_cookie
                    && slot.storage == storage
                    && slot.cookie == cookie
            })
            .ok_or(E_INVALIDARG)?;
        if registry.shaders[index].references != 0 {
            return Err(BUSY);
        }

        registry.shaders[index].state = State::Retiring;
        Ok((index, registry.shaders[index]))
    });
    let (index, shader) = match owned {
        Ok(owned) => owned,
        Err(status) => return status,
    };
    unsafe { ql_dx12_vk_shader_destroy(shader.owner);shader.projection.release(); };
    let released = native_objects::ql_dx12_native_external_child_release(shader.claim);
    assert!(released >= 0, "retiring shader owns claim");
    with_registry(|registry| {
        registry.shaders[index] = Shader::vacant();
        registry.roots[shader.root].references -= 1;
    });
    0
}

/// Typed immutable IO comes from the exact pinned compiler generation. A zero
/// record means only legacy strict interface support, never fabricated usage.
fn valid_stage_io(stage: u32, io: &NativeIoRequirements, resources: &[u32; 64]) -> bool {
    if io.version == 0 {
        return *io == NativeIoRequirements::default();
    }
    if io.version != IO_VERSION
        || io.bytes as usize != core::mem::size_of::<NativeIoRequirements>()
        || io.resource_bytes != *resources
        || !matches!(stage, STAGE_VERTEX | STAGE_PIXEL | STAGE_GEOMETRY | STAGE_HULL | STAGE_DOMAIN)
    {
        return false;
    }
    if matches!(stage,STAGE_HULL|STAGE_DOMAIN){
        let t=io.tessellation;
        if !(1..=32).contains(&t[0]) || !(1..=3).contains(&t[2]) || io.patch_count>crate::shader_native_contract::SIGNATURE_LIMIT{return false;}
        if stage==STAGE_HULL {if !(1..=32).contains(&t[1]) || !(1..=4).contains(&t[3]) || !(1..=4).contains(&t[4]){return false;}}
        else if t[1]!=0 || t[3]!=0 || t[4]!=0{return false;}
        for (i,p) in io.patches.iter().enumerate(){
            if i>=io.patch_count as usize{if *p!=crate::shader_native_contract::NativeSignature::default(){return false;}continue;}
            if !crate::shader_native_contract::valid_patch_signature(p) || io.patches[..i].iter().any(|q|q.register==p.register&&q.mask&p.mask!=0){return false;}
        }
    }else if io.patch_count!=0 || io.patches.iter().any(|p|*p!=crate::shader_native_contract::NativeSignature::default()) || io.tessellation!=[0;5]{return false;}
    for (entries, input) in [(&io.inputs, true), (&io.outputs, false)] {
        if entries.iter().map(|&v|(0..4).filter(|&lane|v&(1<<lane)!=0 && matches!(crate::shader_native_contract::io_lane_system(v,lane),2|3)).count() as u32).sum::<u32>()>8{return false;}
        for (register, entry) in entries.iter().enumerate() {
            if stage == STAGE_PIXEL && !input && register >= 8 && *entry != 0 {
                return false;
            }
            if *entry == 0 {
                continue;
            }
            if crate::shader_native_contract::mixed_builtin_io(*entry){
                if !crate::shader_native_contract::valid_mixed_builtin_io(*entry) || (stage==STAGE_VERTEX && input) || (stage==STAGE_PIXEL && !input){return false;}
                for lane in 0..4 {if entry&(1<<lane)==0{continue;}
                    let kind=crate::shader_native_contract::io_lane_kind(*entry,lane);let sys=crate::shader_native_contract::io_lane_system(*entry,lane);
                    let valid=match (stage,input,sys){
                        (_,_,0)=>true,
                        (STAGE_VERTEX,false,2|3)|(STAGE_PIXEL,true,2|3)|(STAGE_GEOMETRY,_,2|3)|(STAGE_HULL,_,2|3)|(STAGE_DOMAIN,_,2|3)=>kind==3,
                        (STAGE_VERTEX,false,4)|(STAGE_GEOMETRY,false,4|5|7)|(STAGE_PIXEL,true,5|7|9|10)=>kind==1,
                        _=>false,
                    };if !valid{return false;}
                }continue;
            }
            let mask = entry & 15;
            let kind = (entry >> 8) & 3;
            let used = (entry >> 12) & 15;
            let system = (entry >> 16) & 255;
            if system==0 {
                if !crate::shader_native_contract::valid_generic_io(*entry) ||
                    ((stage==STAGE_VERTEX && input || stage==STAGE_PIXEL && !input) && (!matches!(mask,1|3|7|15) || entry>>24!=0)){return false;}
                continue;
            }
            let distance=system==2;let cull=(entry>>24)&15;
            if entry & !(if distance{0x0fff_f30f}else{0x00ff_f30f}) != 0
                || (if distance{mask==0 || kind!=3 || cull&!mask!=0}else{!matches!(mask,1|3|7|15)})
                || !matches!(kind, 1 | 2 | 3)
                || (!distance && used == 0)
                || used & !mask != 0
            {
                return false;
            }
            let valid = match (stage, input, system) {
                (_, _, 0) => true,
                (STAGE_VERTEX,false,2)|(STAGE_PIXEL,true,2)|(STAGE_GEOMETRY,_,2)|(STAGE_HULL,_,2)|(STAGE_DOMAIN,_,2)=>kind==3,
                (STAGE_VERTEX, true, 6 | 8) => kind == 1 && mask == 1,
                (STAGE_VERTEX, false, 1) | (STAGE_PIXEL, true, 1) | (STAGE_GEOMETRY,_,1) | (STAGE_HULL,_,1) | (STAGE_DOMAIN,_,1) => kind == 3 && mask == 15,
                (STAGE_VERTEX, false, 4) | (STAGE_GEOMETRY,false,4|5|7) | (STAGE_PIXEL,true,5|7|9|10) => kind == 1 && mask == 1,
                _ => false,
            };
            if !valid {
                return false;
            }
        }
    }
    true
}
fn distance_lanes(entries:&[u32;32],cull:bool)->([bool;8],usize){
    let mut lanes=[false;8];let mut count=0;
    for &entry in entries{for lane in 0..4{if entry&(1<<lane)!=0 && crate::shader_native_contract::io_lane_system(entry,lane)==if cull{3}else{2}{
        if count<8{lanes[count]=entry&(1<<(12+lane))!=0;}count+=1;
    }}}(lanes,count)
}
fn graphics_io_matches(vertex: &NativeIoRequirements, pixel: &NativeIoRequirements,fragment:bool) -> bool {
    if vertex.version==0 && pixel.version==0{return true;}
    if vertex.version!=IO_VERSION || pixel.version!=IO_VERSION{return false;}
    for cull in [false,true]{
        let(written,produced)=distance_lanes(&vertex.outputs,cull);let(read,required)=distance_lanes(&pixel.inputs,cull);
        if produced>8 || required>8 || read[..required].iter().enumerate().any(|(i,used)|*used && (i>=produced || !written[i])){return false;}
    }
    for (register,&entry) in pixel.inputs.iter().enumerate(){
        let generic=crate::shader_native_contract::generic_io_projection(entry);
        if (generic>>12)&15!=0 && !crate::shader_native_contract::generic_io_matches(crate::shader_native_contract::generic_io_projection(vertex.outputs[register]),generic){return false;}
        for lane in 0..4 {if entry&(1<<(12+lane))==0{continue;}
            match crate::shader_native_contract::io_lane_system(entry,lane){
                0|2|3=>{},
                1=>{if !fragment && !vertex.outputs.iter().any(|&v|(v>>16)&255==1 && v&(1<<(12+lane))!=0){return false;}},
                5|7|9|10 if fragment=>{},// Generated fragment inputs are not location varyings.
                _=>return false,
            }
        }
    }true
}

/// Actual shader stage metadata is consumed by the private info query. Future
/// pipeline code must additionally acquire an ownership lease before borrowing
/// the backend module; a metadata query never grants backend object access.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ShaderInfo {
    pub stage: u32,
    pub reserved: u32,
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_shader_info(
    device: usize,
    device_cookie: u64,
    storage: usize,
    cookie: u64,
    output: *mut ShaderInfo,
) -> i32 {
    if output.is_null() {
        return E_INVALIDARG;
    }
    let info = with_registry(|registry| {
        registry
            .shaders
            .iter()
            .find(|slot| {
                slot.state == State::Live
                    && slot.device == device
                    && slot.device_cookie == device_cookie
                    && slot.storage == storage
                    && slot.cookie == cookie
            })
            .map(|slot| ShaderInfo {
                stage: slot.stage,
                reserved: 0,
            })
    });
    match info {
        Some(info) => {
            unsafe { output.write(info) };
            0
        }
        None => E_INVALIDARG,
    }
}

/// Exact native device/root generation metadata. Equality is meaningful only
/// while a separate typed owner or binding lease retains that identity.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RootIdentity {
    device: usize,
    device_cookie: u64,
    storage: usize,
    cookie: u64,
}

/// One typed empty-root reference, uniquely owned until explicit release.
pub struct PipelineRootLease {
    index: usize,
    identity: RootIdentity,
    adapter: usize,
    owner: usize,
    flags: u32,
    plan: RootPlan,
    wide:wide_roots::Owned,
    mapping:root_projection::Mapping,
    owned_layout:bool,
}
impl PipelineRootLease{pub fn cache_parts(&self)->(u32,RootPlan,wide_roots::Owned){(self.flags,self.plan,self.wide)}}


/// Static buffer access information carried with the pipeline after shader destruction.
// Keep one compact sorted declaration map per consumed stage. The same
// descriptor may need PIXEL,NON_PIXEL or both read states,while different
// elements of a shared table may use different structures and stage states.
#[derive(Clone,Copy)]
struct SrvStageLayouts {
    count:u16,states:u16,
    ranges:[crate::shader_native_contract::NativeSrvLayout;SRV_LAYOUT_LIMIT],
}
impl SrvStageLayouts {
    const EMPTY:Self=Self{count:0,states:0,ranges:[crate::shader_native_contract::NativeSrvLayout::EMPTY;SRV_LAYOUT_LIMIT]};
}
#[derive(Clone,Copy)]
pub struct SrvElementRequirements{pub stride:u16,pub format:u16,pub image_shape:u16,pub flags:u16,pub states:u32}
#[derive(Clone,Copy)]
pub struct SrvLayoutSet {count:u8,stages:[SrvStageLayouts;5]}
impl SrvLayoutSet {
    pub const EMPTY:Self=Self{count:0,stages:[SrvStageLayouts::EMPTY;5]};
    pub fn append(&mut self,frame:&crate::shader_native_contract::NativeSrvLayouts,states:u32)->Result<(),i32>{
        self.append_namespaces(frame,states,0)
    }
    pub fn append_namespaces(&mut self,frame:&crate::shader_native_contract::NativeSrvLayouts,states:u32,shadow:u64)->Result<(),i32>{
        if !frame.valid(){return Err(E_INVALIDARG);}
        if frame.count==0{return Ok(());}
        let mut stage=SrvStageLayouts{count:frame.count as u16,states:states as u16,ranges:frame.ranges};
        for previous in &self.stages[..self.count as usize]{for a in &previous.ranges[..previous.count as usize]{for b in &stage.ranges[..stage.count as usize]{
            if a.binding%64==b.binding%64 && (a.role()!=b.role()) && u16::from(a.first)<u16::from(b.first)+u16::from(b.count) && u16::from(b.first)<u16::from(a.first)+u16::from(a.count){return Err(E_INVALIDARG);}
        }}}
        for r in &mut stage.ranges[..stage.count as usize]{if r.reserved==0 && shadow&(1u64<<(r.binding%64))!=0{r.binding=r.binding%64+64;}}
        stage.ranges[..stage.count as usize].sort_unstable_by_key(|r|(r.binding,r.first));
        let mut count=0usize;
        for index in 0..stage.count as usize {
            let current=stage.ranges[index];
            if count!=0 {
                let previous=&mut stage.ranges[count-1];
                if previous.binding==current.binding {
                    let end=u16::from(previous.first)+u16::from(previous.count);
                    let same=previous.compatible_type(current);
                    if u16::from(current.first)<end && !same{return Err(E_INVALIDARG);}
                    if same && u16::from(current.first)<=end{
                        previous.reserved|=current.access();
                        previous.count=(end.max(u16::from(current.first)+u16::from(current.count))-u16::from(previous.first)) as u8;continue;
                    }
                }
            }
            stage.ranges[count]=current;count+=1;
        }
        stage.count=count as u16;
        stage.ranges[count..].fill(crate::shader_native_contract::NativeSrvLayout::EMPTY);
        for previous in &self.stages[..self.count as usize]{
            if previous.states==stage.states && previous.count==stage.count && previous.ranges==stage.ranges{return Ok(());}
            for a in &previous.ranges[..previous.count as usize]{
                for b in &stage.ranges[..stage.count as usize]{
                    if a.binding==b.binding && u16::from(a.first)<u16::from(b.first)+u16::from(b.count) && u16::from(b.first)<u16::from(a.first)+u16::from(a.count) && !a.compatible_type(*b){return Err(E_INVALIDARG);}
                }
            }
        }
        if self.count as usize==self.stages.len(){return Err(NO_INTERFACE);}
        self.stages[self.count as usize]=stage;self.count+=1;Ok(())
    }
    pub fn contains_binding(&self,binding:usize)->bool{
        self.stages[..self.count as usize].iter().any(|stage|stage.ranges[..stage.count as usize].iter().any(|r|usize::from(r.binding)==binding))
    }
    pub fn get(&self,binding:usize,element:u32)->Option<SrvElementRequirements>{
        let mut result=None;
        for stage in &self.stages[..self.count as usize]{
            let Some(index)=stage.ranges[..stage.count as usize].partition_point(|r|(r.binding as usize,u32::from(r.first))<=(binding,element)).checked_sub(1)else{continue;};
            let r=stage.ranges[index];
            if r.binding as usize!=binding || element>=u32::from(r.first)+u32::from(r.count){continue;}
            let image=r.is_image();
            let out=result.get_or_insert(SrvElementRequirements{stride:if image{0}else{r.stride},format:u16::from(r.format),image_shape:0,flags:0,states:0});
            if image{out.image_shape|=r.stride;}
            out.flags|=r.reserved;
            out.states|=if r.is_uav(){8}else{u32::from(stage.states)};
        }
        result
    }
}
#[derive(Clone, Copy)]
pub struct BufferRequirements {
    pub projection:root_projection::Mapping,
    pub srv_layouts:SrvLayoutSet,
    pub sampler_elements:crate::shader_native_contract::NativeSamplerModes,
    pub bytes: [u32; 64],
    pub strides: [u16; 64],
    pub formats: [u16;64],
    pub image_shapes:[u16;64],
    pub pixel_reads: u64,
    pub non_pixel_reads: u64,
    pub sampled_images: u64,
    pub samplers: u64,
    pub comparison_samplers:u64,
    pub root_uniforms: u64,
    pub storage_srvs: u64,
    pub storage_uavs: u64,
    pub storage_images:u64,
    pub counter_bindings:u64,
    pub buffer_bounds: u64,
}
impl BufferRequirements {
    pub const EMPTY: Self = Self {
        projection:root_projection::Mapping::EMPTY,
        srv_layouts:SrvLayoutSet::EMPTY,
        sampler_elements:crate::shader_native_contract::NativeSamplerModes::EMPTY,
        bytes: [0; 64], strides: [0; 64], formats: [0;64], image_shapes:[0;64], pixel_reads: 0, non_pixel_reads: 0, sampled_images: 0, samplers: 0, comparison_samplers:0, root_uniforms: 0, storage_srvs: 0, storage_uavs: 0, storage_images:0, counter_bindings:0, buffer_bounds: 0,
    };
}

/// A construction lease pins the actual CS module and requested matching root.
/// Consuming it either releases both references or transfers the root reference
/// to a successfully created pipeline. It is never a metadata-only handle query.
pub struct ComputePipelineInputs {
    root: PipelineRootLease,
    shader_index: usize,
    shader_cookie: u64,
    pub module_owner: usize,
    pub buffers: BufferRequirements,
}

impl ComputePipelineInputs {
    pub fn adapter(&self) -> usize {
        self.root.adapter
    }

    pub fn layout_owner(&self) -> usize {
        self.root.owner
    }

    pub fn root_identity(&self) -> RootIdentity {
        self.root.identity
    }
}

fn same_root_definition(a:&Root,b:&Root)->bool {
    a.flags==b.flags && if a.wide.address==0 || b.wide.address==0 {
        a.wide.address==b.wide.address && a.plan==b.plan
    }else{a.wide.root_count==b.wide.root_count && a.wide.entries()==b.wide.entries()}
}

pub fn retain_compute_pipeline_inputs(
    device: usize,
    device_cookie: u64,
    root_storage: usize,
    root_cookie: u64,
    shader_storage: usize,
    shader_cookie: u64,
) -> Result<ComputePipelineInputs, i32> {
    with_registry(|registry| -> Result<ComputePipelineInputs,i32> {
        let root_index = registry
            .root(device, device_cookie, root_storage, root_cookie)
            .ok_or(E_INVALIDARG)?;
        let shader_index = registry
            .shaders
            .iter()
            .position(|slot| {
                slot.state == State::Live
                    && slot.device == device
                    && slot.device_cookie == device_cookie
                    && slot.storage == shader_storage
                    && slot.cookie == shader_cookie
                    && slot.stage == STAGE_COMPUTE
                    && same_root_definition(&registry.roots[slot.root],&registry.roots[root_index])
            })
            .ok_or(E_INVALIDARG)?;
        let mut srv_layouts=SrvLayoutSet::EMPTY;
        srv_layouts.append(&registry.shaders[shader_index].srv_layouts,SRV_NON_PIXEL_READ)?;
        let root_references = registry.roots[root_index]
            .references
            .checked_add(1)
            .ok_or(BUSY)?;
        let shader_references = registry.shaders[shader_index]
            .references
            .checked_add(1)
            .ok_or(BUSY)?;

        // Publish both reference changes only after every check succeeds.
        registry.roots[root_index].references = root_references;
        registry.shaders[shader_index].references = shader_references;
        Ok(ComputePipelineInputs {
            root: PipelineRootLease {
                index: root_index,
                identity: RootIdentity {
                    device,
                    device_cookie,
                    storage: root_storage,
                    cookie: root_cookie,
                },
                adapter: registry.roots[root_index].adapter,
                owner: registry.roots[root_index].owner,
                flags: registry.roots[root_index].flags,
                plan: if registry.roots[root_index].wide.address!=0{registry.shaders[shader_index].projection.plan}else{registry.roots[root_index].plan},
                wide:registry.roots[root_index].wide,
                mapping:root_projection::Mapping::EMPTY,
                owned_layout:false,
            },
            shader_index,
            shader_cookie,
            module_owner: registry.shaders[shader_index].owner,
            buffers: BufferRequirements {
                projection:root_projection::Mapping::EMPTY,
                srv_layouts,
                sampler_elements:registry.shaders[shader_index].sampler_elements,
                bytes: registry.shaders[shader_index].resource_bytes,
                strides: registry.shaders[shader_index].buffer_strides,
                formats: registry.shaders[shader_index].buffer_formats,
                image_shapes:registry.shaders[shader_index].image_shapes,
                non_pixel_reads: u64::MAX,
                pixel_reads: 0,
                sampled_images: registry.shaders[shader_index].sampled[0],
                samplers: registry.shaders[shader_index].sampled[1],
                comparison_samplers:registry.shaders[shader_index].comparison_samplers,
                root_uniforms: registry.shaders[shader_index].sampled[2],
                storage_srvs: registry.shaders[shader_index].sampled[3],
                storage_uavs: registry.shaders[shader_index].sampled[4],
                storage_images:registry.shaders[shader_index].storage_images,
                counter_bindings:registry.shaders[shader_index].counter_bindings,
                buffer_bounds: registry.shaders[shader_index].sampled[5],
            },
        })
    })
}

/// Construction-only physical state. Size queries merely pin the logical inputs.
fn prepare_pipeline_layout(root:&mut PipelineRootLease,buffers:&mut BufferRequirements,projection:root_projection::Owned)->Result<(),i32>{
    if root.wide.address!=0 {
        let mapping=root_projection::Mapping::copy(&projection,root.wide)?;
        let mut owner=0;let mut status=unsafe{create_layout(root.adapter,&root.plan,&mut owner)};
        if status>=0 && owner==0{status=E_FAIL;}
        if status<0{if owner!=0{unsafe{ql_dx12_vk_layout_destroy(owner)};}unsafe{mapping.release()};return Err(status);}
        root.owner=owner;root.owned_layout=true;root.mapping=mapping;buffers.projection=mapping;
    }
    Ok(())
}
pub fn prepare_compute_pipeline_layout(inputs:&mut ComputePipelineInputs)->Result<(),i32>{
    let projection=with_registry(|r|r.shaders[inputs.shader_index].projection);
    prepare_pipeline_layout(&mut inputs.root,&mut inputs.buffers,projection)
}
pub fn prepare_graphics_pipeline_layout(inputs:&mut GraphicsPipelineInputs)->Result<(),i32>{
    if let Some(union)=inputs.union {
        let projections=with_registry(|r|[
            r.shaders[inputs.vertex_index].projection,
            inputs.pixel_index.map_or(root_projection::Owned::EMPTY,|i|r.shaders[i].projection),
            inputs.geometry.map_or(root_projection::Owned::EMPTY,|(i,_)|r.shaders[i].projection),
            inputs.tessellation.map_or(root_projection::Owned::EMPTY,|t|r.shaders[t[0].0].projection),
            inputs.tessellation.map_or(root_projection::Owned::EMPTY,|t|r.shaders[t[1].0].projection),
        ]);
        let frozen=union.freeze(&projections)?;
        let result=prepare_pipeline_layout(&mut inputs.root,&mut inputs.buffers,frozen);
        unsafe{frozen.release()};result?;
        let mut status=unsafe{ql_dx12_vk_layout_stage_remaps(inputs.root.owner,&union.maps)};
        if status>=0{status=unsafe{ql_dx12_vk_layout_stage_array_remaps(inputs.root.owner,&union.arrays)};}
        if status<0{return Err(status);}
        if union.sampler_count!=0 {
            let mut samplers=[0usize;root_projection::STATIC_BANK_CAPACITY];
            let mut stages=[0u32;root_projection::STATIC_BANK_CAPACITY];
            let mut metadata=[0u64;root_projection::STATIC_BANK_CAPACITY];
            for i in 0..union.sampler_count as usize {
                samplers[i]=inputs.root.wide.sampler_owner(union.samplers[i].entry as usize).ok_or(E_INVALIDARG)?;
                stages[i]=union.samplers[i].stages;
                let p=inputs.root.wide.entries()[union.samplers[i].entry as usize].sampler;
                metadata[i]=sampler_binding_metadata(if p[9]!=0{p[8]}else{0},p[7],p[6]);
            }
            let status=unsafe{ql_dx12_native_layout_static_sampler_bank(inputs.root.owner,union.sampler_count,samplers.as_ptr(),stages.as_ptr(),metadata.as_ptr())};
            if status<0{return Err(status);}
        }
        Ok(())
    }else{
        let projection=with_registry(|r|r.shaders[inputs.projection_index].projection);
        prepare_pipeline_layout(&mut inputs.root,&mut inputs.buffers,projection)
    }
}

/// Vulkan pipeline creation consumes the module synchronously. Once an actual
/// pipeline exists, its module may retire; the independent typed root reference
/// remains with the pipeline until actual pipeline destruction has completed.
pub fn finish_compute_pipeline_inputs(inputs: ComputePipelineInputs) -> PipelineRootLease {
    with_registry(|registry| {
        let shader = &mut registry.shaders[inputs.shader_index];
        assert!(
            shader.state == State::Live
                && shader.cookie == inputs.shader_cookie
                && shader.references != 0,
            "pipeline construction pins exact shader identity"
        );
        shader.references -= 1;
    });
    inputs.root
}

pub fn release_pipeline_root(lease: PipelineRootLease) {
    if lease.owned_layout{unsafe{ql_dx12_vk_layout_destroy(lease.owner)};}
    unsafe{lease.mapping.release()};
    with_registry(|registry| {
        let root = &mut registry.roots[lease.index];
        assert!(
            root.state == State::Live
                && root.device == lease.identity.device
                && root.device_cookie == lease.identity.device_cookie
                && root.storage == lease.identity.storage
                && root.cookie == lease.identity.cookie
                && root.references != 0,
            "pipeline owns exact root reference"
        );
        root.references -= 1;
    });
}

pub fn release_compute_pipeline_inputs(inputs: ComputePipelineInputs) {
    release_pipeline_root(finish_compute_pipeline_inputs(inputs));
}

/// Numeric construction snapshot only; source module, metadata and projection
/// owners remain unchanged and pinned by the ordinary shader references.
fn remap_stage(source:Shader,map:&root_projection::StageRemap,arrays:&root_projection::StageArrayRemap)->Result<Shader,i32>{
    let mut out=source;out.resource_bytes=[0;64];out.io.resource_bytes=[0;64];out.buffer_strides=[0;64];out.buffer_formats=[0;64];out.image_shapes=[0;64];out.shareable_srvs=[0;64];
    out.sampler_elements=crate::shader_native_contract::NativeSamplerModes::EMPTY;
    out.srv_layouts.strides=[0;64];out.srv_layouts.formats=[0;64];
    for old in 0..64{let new=map.bindings[old] as usize;if new>=64{continue;}
        out.resource_bytes[new]=source.resource_bytes[old];out.io.resource_bytes[new]=source.io.resource_bytes[old];
        out.buffer_strides[new]=source.buffer_strides[old];out.buffer_formats[new]=source.buffer_formats[old];out.image_shapes[new]=source.image_shapes[old];out.shareable_srvs[new]=source.shareable_srvs[old];
        out.srv_layouts.strides[new]=source.srv_layouts.strides[old];out.srv_layouts.formats[new]=source.srv_layouts.formats[old];
        out.sampler_elements.ordinary[new]=source.sampler_elements.ordinary[old];out.sampler_elements.comparison[new]=source.sampler_elements.comparison[old];
    }
    out.srv_layouts.mixed=map.mask(source.srv_layouts.mixed)?;
    for range in &mut out.srv_layouts.ranges[..out.srv_layouts.count as usize]{let old=u32::from(range.binding);let target=map.bindings[(old%64) as usize];if target>=64{return Err(E_INVALIDARG);}range.first=u8::try_from(u32::from(range.first)+arrays.first[target as usize]).map_err(|_|E_INVALIDARG)?;range.binding=(target+(old/64)*64) as u8;}
    out.counter_bindings=map.mask(source.counter_bindings)?;out.storage_images=map.mask(source.storage_images)?;out.comparison_samplers=map.mask(source.comparison_samplers)?;
    for i in 0..6{out.sampled[i]=map.mask(source.sampled[i])?;}Ok(out)
}

/// A single construction owner retains both graphics modules and their exact
/// requested empty root. It cannot be copied or used as a recorded command lease.
pub struct GraphicsPipelineInputs {
    root: PipelineRootLease,
    vertex_index: usize,
    projection_index:usize,
    union:Option<root_projection::Union>,
    vertex_cookie: u64,
    pixel_index: Option<usize>,
    pixel_cookie: u64,
    vertex_inputs: [u32; 32],
    pixel_outputs:[u32;8],
    pixel_io_known:bool,
    rasterizer_discard:bool,
    vertex_owner: usize,
    pixel_owner: usize,
    geometry:Option<(usize,u64)>,
    geometry_owner:usize,
    tessellation:Option<[(usize,u64);2]>,
    tessellation_owners:[usize;2],
    patch_points:u32,
    pub buffers: BufferRequirements,
}

impl GraphicsPipelineInputs {
    pub fn vertex_inputs(&self) -> &[u32; 32] {
        &self.vertex_inputs
    }
    pub fn rasterizer_discard(&self)->bool {self.rasterizer_discard}
    pub fn output_coverage(&self)->bool {unsafe{ql_dx12_vk_shader_writes_coverage(self.pixel_owner)!=0}}
    pub fn pixel_output_masks(&self)->[u32;8] {if self.pixel_io_known {self.pixel_outputs.map(|value|value&15)}else{[15;8]}}
    pub fn output_formats_match(&self,formats:&[u32])->bool {
        formats.iter().enumerate().all(|(i,&format)| {
            let output=self.pixel_outputs[i];
            let scalar=match format{3|17|42=>1,4|18|43=>2,_=>3};
            output==0 || ((output>>8)&3)==scalar
        })
    }
    pub fn dual_source_outputs_match(&self,format:u32)->bool {
        let scalar=match format{3|17|42=>1,4|18|43=>2,_=>3};
        scalar==3 && self.pixel_outputs[..2].iter().all(|output|*output!=0 && ((*output>>8)&3)==scalar)
    }
    pub fn input_layout_allowed(&self) -> bool {
        self.root.flags & 1 != 0
    }
    pub fn adapter(&self) -> usize {
        self.root.adapter
    }

    pub fn layout_owner(&self) -> usize {
        self.root.owner
    }

    pub fn vertex_owner(&self) -> usize {
        self.vertex_owner
    }

    pub fn pixel_owner(&self) -> usize {
        self.pixel_owner
    }

    pub fn geometry_owner(&self)->usize{self.geometry_owner}
    pub fn tessellation_owners(&self)->[usize;2]{self.tessellation_owners}
    pub fn patch_points(&self)->u32{self.patch_points}
    pub fn root_identity(&self) -> RootIdentity {
        self.root.identity
    }
}

/// Validate every same-device stage/root identity and checked reference count
/// before changing any count. No module is borrowed without this unique owner.
pub fn retain_graphics_pipeline_inputs(
    device: usize,
    device_cookie: u64,
    root_storage: usize,
    root_cookie: u64,
    vertex_storage: usize,
    vertex_cookie: u64,
    pixel_storage: usize,
    pixel_cookie: u64,
    geometry_storage:usize,geometry_cookie:u64,
    hull_storage:usize,hull_cookie:u64,domain_storage:usize,domain_cookie:u64,
) -> Result<GraphicsPipelineInputs, i32> {
    native_objects::with_device_admission(device, device_cookie, || {
        // The native device admission already owns the common policy lock.
        // Only this pure shader-registry validation and count commit runs here.
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let root_index = registry
            .root(device, device_cookie, root_storage, root_cookie)
            .ok_or(E_INVALIDARG)?;
        let shader_index = |storage, cookie, stage| {
            registry.shaders.iter().position(|shader| {
                shader.state == State::Live
                    && shader.device == device
                    && shader.device_cookie == device_cookie
                    && shader.storage == storage
                    && shader.cookie == cookie
                    && shader.stage == stage
                    && same_root_definition(&registry.roots[shader.root],&registry.roots[root_index])
            })
        };
        let vertex_index =
            shader_index(vertex_storage, vertex_cookie, STAGE_VERTEX).ok_or(E_INVALIDARG)?;
        let supplied_pixel=if pixel_storage!=0 {Some(shader_index(pixel_storage,pixel_cookie,STAGE_PIXEL).ok_or(E_INVALIDARG)?)}else{if pixel_cookie!=0{return Err(E_INVALIDARG);}None};
        let geometry_index=if geometry_storage!=0 {Some(shader_index(geometry_storage,geometry_cookie,STAGE_GEOMETRY).ok_or(E_INVALIDARG)?)}else{if geometry_cookie!=0{return Err(E_INVALIDARG);}None};
        let tessellation=if hull_storage!=0 || domain_storage!=0 {
            Some([(shader_index(hull_storage,hull_cookie,STAGE_HULL).ok_or(E_INVALIDARG)?,hull_cookie),(shader_index(domain_storage,domain_cookie,STAGE_DOMAIN).ok_or(E_INVALIDARG)?,domain_cookie)])
        }else{if hull_cookie!=0 || domain_cookie!=0{return Err(E_INVALIDARG);}None};
        let vs=&registry.shaders[vertex_index];let gs=geometry_index.map(|i|&registry.shaders[i]);
        let discard=gs.is_some_and(|g|g.stream_output_discard);
        let pixel_index=if discard{None}else{supplied_pixel};
        let ps=pixel_index.map(|i|&registry.shaders[i]);
        let hs=tessellation.map(|t|&registry.shaders[t[0].0]);let ds=tessellation.map(|t|&registry.shaders[t[1].0]);
        if let (Some(hs),Some(ds))=(hs,ds){
            if !graphics_io_matches(&vs.io,&hs.io,false) || !graphics_io_matches(&hs.io,&ds.io,false) || hs.io.tessellation[1]!=ds.io.tessellation[0] || hs.io.tessellation[2]!=ds.io.tessellation[2]{return Err(E_INVALIDARG);}
            for patch in &ds.io.patches[..ds.io.patch_count as usize]{
                if !hs.io.patches[..hs.io.patch_count as usize].iter().any(|p|p.register==patch.register && p.system_value==patch.system_value && p.component_type==patch.component_type && p.mask&patch.mask==patch.mask){return Err(E_INVALIDARG);}
            }
        }
        let raster=ds.unwrap_or(vs);
        let final_stage=gs.unwrap_or(raster);
        if !discard && final_stage.io.version==IO_VERSION && !final_stage.io.outputs.iter().any(|p|(p>>16)&255==1){return Err(E_INVALIDARG);}
        if gs.is_some_and(|g|!graphics_io_matches(&raster.io,&g.io,false)) || ps.is_some_and(|p|!graphics_io_matches(&final_stage.io,&p.io,true)){return Err(E_INVALIDARG);}
        let pixel_outputs=ps.map_or([0;8],|p|p.io.outputs[..8].try_into().unwrap());
        let pixel_io_known=ps.is_none_or(|p|p.io.version==IO_VERSION);
        let stage_shaders=[Some(vs),ps,gs,hs,ds];
        let wide=registry.roots[root_index].wide;
        // Identical stage projections share one physical interface. Different
        // projections need explicit cross-stage remapping, not index aliasing.
        // A stage with no physical bindings can use the participating stages'
        // shared layout unchanged. Choose an actual nonempty interface owner;
        // do not reject a declaration-free or root-denied stage unnecessarily.
        let projection_shader=stage_shaders.into_iter().flatten().find(|shader|shader.projection.plan.count!=0).unwrap_or(vs);
        let projection_index=if projection_shader.stage==STAGE_VERTEX{vertex_index}else if projection_shader.stage==STAGE_PIXEL{pixel_index.unwrap()}else if projection_shader.stage==STAGE_GEOMETRY{geometry_index.unwrap()}else{tessellation.unwrap()[usize::from(projection_shader.stage==STAGE_DOMAIN)].0};
        let base_plan=if wide.address!=0{projection_shader.projection.plan}else{registry.roots[root_index].plan};
        let different=wide.address!=0 && stage_shaders.into_iter().flatten().any(|shader|shader.projection.plan.count!=0 && (shader.projection.plan!=base_plan || shader.projection.origins()!=projection_shader.projection.origins()));
        let union=if different{
            let projections=stage_shaders.map(|shader|shader.map_or(root_projection::Owned::EMPTY,|shader|shader.projection));
            Some(match root_projection::Union::build(&projections){Ok(union)=>union,Err(NO_INTERFACE)=>{
                let shapes=stage_shaders.map(|shader|core::array::from_fn(|i|shader.filter(|s|(s.sampled[0]|s.sampled[3])&(1u64<<i)!=0 && s.sampled[0]&s.sampled[3]&(1u64<<i)==0).map_or(0,|s|s.shareable_srvs[i])));
                root_projection::Union::build_shared_images(&projections,&shapes)?
            },Err(status)=>return Err(status)})
        }else{None};
        let binding_plan=union.map_or(base_plan,|union|union.plan);
        let mut stage_copies=[None;5];
        if let Some(union)=union{for i in 0..5{if let Some(source)=stage_shaders[i]{stage_copies[i]=Some(remap_stage(*source,&union.maps[i],&union.arrays[i])?);}}}
        let stage_shaders=if union.is_some(){stage_copies.each_ref().map(|shader|shader.as_ref())}else{stage_shaders};
        let mut images=0;let mut storage=0;let mut namespaces=0;
        for shader in stage_shaders.into_iter().flatten(){images|=shader.sampled[0];storage|=shader.sampled[3];for r in &shader.srv_layouts.ranges[..shader.srv_layouts.count as usize]{if r.reserved==0 && r.binding>=64{namespaces|=1u64<<(r.binding%64);}}}
        namespaces|=images&storage;
        let mut buffers=BufferRequirements::EMPTY;
        for shader in stage_shaders.into_iter().flatten(){
            buffers.srv_layouts.append_namespaces(&shader.srv_layouts,if shader.stage==STAGE_PIXEL{SRV_PIXEL_READ}else{SRV_NON_PIXEL_READ},namespaces)?;
            if buffers.storage_images&(shader.sampled[0]|shader.sampled[1]|shader.sampled[2]|shader.sampled[3]|shader.sampled[4])!=0 || shader.storage_images&(buffers.sampled_images|buffers.samplers|buffers.root_uniforms|buffers.storage_srvs|buffers.storage_uavs)!=0{return Err(E_INVALIDARG);}
            buffers.storage_images|=shader.storage_images;buffers.counter_bindings|=shader.counter_bindings;
            if !buffers.sampler_elements.merge(&shader.sampler_elements){return Err(E_INVALIDARG);}
            buffers.comparison_samplers|=shader.comparison_samplers;
            buffers.sampled_images|=shader.sampled[0];buffers.samplers|=shader.sampled[1];buffers.root_uniforms|=shader.sampled[2];buffers.storage_srvs|=shader.sampled[3];buffers.storage_uavs|=shader.sampled[4];buffers.buffer_bounds|=shader.sampled[5];
            for i in 0..64 {
                if (shader.sampled[0]|shader.storage_images)&(1u64<<i)!=0 {let precise=shader.sampled[0]&(1u64<<i)!=0 && shader.srv_layouts.version==crate::shader_native_contract::RESOURCE_LAYOUT_VERSION && shader.srv_layouts.ranges[..shader.srv_layouts.count as usize].iter().any(|r|r.binding as usize==i && r.reserved==crate::shader_native_contract::SRV_LAYOUT_IMAGE);
                    if !precise && buffers.image_shapes[i]!=0 && buffers.image_shapes[i]!=shader.image_shapes[i]{return Err(E_INVALIDARG);}buffers.image_shapes[i]=shader.image_shapes[i];}
                if shader.storage_images&(1u64<<i)!=0 {if buffers.formats[i]!=0 && shader.buffer_formats[i]!=0 && buffers.formats[i]!=shader.buffer_formats[i]{return Err(E_INVALIDARG);}if shader.buffer_formats[i]!=0{buffers.formats[i]=shader.buffer_formats[i];}}
                if buffers.bytes[i]!=0 && shader.resource_bytes[i]!=0 && matches!(binding_plan.parameters[i].kind,6|7) && (buffers.strides[i]!=shader.buffer_strides[i] || buffers.formats[i]!=shader.buffer_formats[i]){return Err(E_INVALIDARG);}
                if shader.resource_bytes[i]!=0 {buffers.strides[i]=shader.buffer_strides[i];buffers.formats[i]=shader.buffer_formats[i];}
                buffers.bytes[i]=buffers.bytes[i].max(shader.resource_bytes[i]);
                if shader.resource_bytes[i]!=0 || shader.sampled[0]&(1u64<<i)!=0 {
                    if shader.stage==STAGE_PIXEL{buffers.pixel_reads|=1u64<<i;}else{buffers.non_pixel_reads|=1u64<<i;}
                }
            }
        }
        if buffers.sampled_images&buffers.samplers!=0{return Err(E_INVALIDARG);}
        let geometry_references=if let Some(i)=geometry_index{Some(registry.shaders[i].references.checked_add(1).ok_or(BUSY)?)}else{None};
        let tessellation_references=if let Some(t)=tessellation{Some([registry.shaders[t[0].0].references.checked_add(1).ok_or(BUSY)?,registry.shaders[t[1].0].references.checked_add(1).ok_or(BUSY)?])}else{None};
        let root_references = registry.roots[root_index]
            .references
            .checked_add(1)
            .ok_or(BUSY)?;
        let vertex_references = registry.shaders[vertex_index]
            .references
            .checked_add(1)
            .ok_or(BUSY)?;
        let pixel_references=if let Some(i)=pixel_index{Some(registry.shaders[i].references.checked_add(1).ok_or(BUSY)?)}else{None};

        registry.roots[root_index].references = root_references;
        registry.shaders[vertex_index].references = vertex_references;
        if let Some(i)=pixel_index{registry.shaders[i].references=pixel_references.unwrap();}
        if let Some(i)=geometry_index{registry.shaders[i].references=geometry_references.unwrap();}
        if let (Some(t),Some(counts))=(tessellation,tessellation_references){for i in 0..2{registry.shaders[t[i].0].references=counts[i];}}
        Ok(GraphicsPipelineInputs {
            root: PipelineRootLease {
                index: root_index,
                identity: RootIdentity {
                    device,
                    device_cookie,
                    storage: root_storage,
                    cookie: root_cookie,
                },
                adapter: registry.roots[root_index].adapter,
                owner: registry.roots[root_index].owner,
                flags: registry.roots[root_index].flags,
                plan: binding_plan,
                wide,
                mapping:root_projection::Mapping::EMPTY,
                owned_layout:false,
            },
            vertex_index,
            projection_index,
            union,
            vertex_cookie,
            pixel_index,
            pixel_cookie,
            vertex_inputs: registry.shaders[vertex_index].vertex_inputs,
            pixel_outputs,
            pixel_io_known,
            rasterizer_discard:discard,
            vertex_owner: registry.shaders[vertex_index].owner,
            pixel_owner: pixel_index.map_or(0,|i|registry.shaders[i].owner),
            geometry:geometry_index.map(|i|(i,geometry_cookie)),
            geometry_owner:geometry_index.map(|i|registry.shaders[i].owner).unwrap_or(0),
            tessellation,
            tessellation_owners:tessellation.map(|t|[registry.shaders[t[0].0].owner,registry.shaders[t[1].0].owner]).unwrap_or([0;2]),
            patch_points:tessellation.map(|t|registry.shaders[t[0].0].io.tessellation[0]).unwrap_or(0),
            buffers,
        })
    })
}

/// A completed graphics pipeline bakes both shader modules. Release their
/// construction references together and transfer the independent root owner.
pub fn finish_graphics_pipeline_inputs(inputs: GraphicsPipelineInputs) -> PipelineRootLease {
    with_registry(|registry| {
        let vertex = &registry.shaders[inputs.vertex_index];
        assert!(vertex.state==State::Live && vertex.cookie==inputs.vertex_cookie && vertex.stage==STAGE_VERTEX && vertex.references!=0,"graphics construction pins vertex identity");
        registry.shaders[inputs.vertex_index].references-=1;
        if let Some(i)=inputs.pixel_index{let pixel=&mut registry.shaders[i];assert!(pixel.state==State::Live && pixel.cookie==inputs.pixel_cookie && pixel.stage==STAGE_PIXEL && pixel.references!=0,"graphics construction pins pixel identity");pixel.references-=1;}
        if let Some(t)=inputs.tessellation{for (i,(index,cookie)) in t.into_iter().enumerate(){let shader=&mut registry.shaders[index];assert!(shader.state==State::Live && shader.cookie==cookie && shader.stage==if i==0{STAGE_HULL}else{STAGE_DOMAIN} && shader.references!=0,"construction retains exact tessellation stages");shader.references-=1;}}
        if let Some((index,cookie))=inputs.geometry{let stage=&mut registry.shaders[index];assert!(stage.state==State::Live&&stage.cookie==cookie&&stage.stage==STAGE_GEOMETRY&&stage.references!=0,"graphics construction pins exact geometry shader");stage.references-=1;}
    });
    inputs.root
}

pub fn release_graphics_pipeline_inputs(inputs: GraphicsPipelineInputs) {
    release_pipeline_root(finish_graphics_pipeline_inputs(inputs));
}

/// An independently selected empty-root binding owns its own reference. Binding
/// a PSO never manufactures this lease or changes command-list root state.
pub struct EmptyRootBindingLease {
    root: PipelineRootLease,
}

impl EmptyRootBindingLease {
    pub fn static_sampler(&self,parameter:usize,comparison:bool)->Result<(usize,u64),i32>{
        if self.root.wide.address!=0{let e=self.root.wide.entries().get(parameter).ok_or(E_INVALIDARG)?;if e.kind!=11{return Err(E_INVALIDARG);}if (e.sampler[9]!=0)!=comparison{return Err(NO_INTERFACE);}return self.root.wide.sampler_owner(parameter).map(|owner|(owner,sampler_binding_metadata(if comparison{e.sampler[8]}else{0},e.sampler[7],e.sampler[6]))).ok_or(E_INVALIDARG);}

        if parameter>=self.root.plan.count as usize || self.root.plan.parameters[parameter].kind!=11{return Err(E_INVALIDARG);}
        if (self.root.plan.static_samplers[parameter][9]!=0)!=comparison{return Err(NO_INTERFACE);}
        with_registry(|r| {let slot=&r.roots[self.root.index];if slot.cookie!=self.root.identity.cookie || slot.static_samplers[parameter]==0{Err(E_INVALIDARG)}else{Ok((slot.static_samplers[parameter],sampler_binding_metadata(if comparison{self.root.plan.static_samplers[parameter][8]}else{0},self.root.plan.static_samplers[parameter][7],self.root.plan.static_samplers[parameter][6])))}})
    }
    pub fn table_extent(&self,parameter:u32)->Result<Option<u32>,i32>{
        if self.root.wide.address==0{return Ok(None);}
        let mut last=None;for e in self.root.wide.entries(){if e.root==parameter && matches!(e.kind,5..=8){let end=if e.count==u32::MAX{e.offset}else{e.offset.checked_add(e.count-1).ok_or(E_INVALIDARG)?};last=Some(last.map_or(end,|old:u32|old.max(end)));}}
        last.map(Some).ok_or(E_INVALIDARG)
    }
    pub fn plan(&self) -> &RootPlan {
        &self.root.plan
    }
    /// Both identities are pinned by leases. The caller holds the common policy
    /// lock, so comparing the pipeline's immutable definition needs no new lease.
    pub unsafe fn matches_pipeline_locked(&self, pipeline: RootIdentity) -> bool {
        if self.root.identity == pipeline {
            return true;
        }
        if self.root.identity.device != pipeline.device
            || self.root.identity.device_cookie != pipeline.device_cookie
        {
            return false;
        }
        let registry = unsafe { &*REGISTRY.0.get() };
        registry
            .root(pipeline.device, pipeline.device_cookie, pipeline.storage, pipeline.cookie)
            .is_some_and(|index| {
                let root = &registry.roots[index];
                root.flags==self.root.flags && if self.root.wide.address!=0{root.wide.address!=0 && root.wide.root_count==self.root.wide.root_count && root.wide.entries()==self.root.wide.entries()}else{root.wide.address==0 && root.plan==self.root.plan}
            })
    }
    pub fn caller_identity(&self) -> (usize, u64) {
        (self.root.identity.storage, self.root.identity.cookie)
    }
    pub fn identity(&self) -> RootIdentity {
        self.root.identity
    }

    pub fn adapter(&self) -> usize {
        self.root.adapter
    }
}

/// Caller retains the returned binding until its recorded/pending list retires.
/// The parent query occurs outside the common lock with the root already pinned.
pub fn retain_empty_root_binding(
    device: usize,
    device_cookie: u64,
    storage: usize,
    cookie: u64,
) -> Result<EmptyRootBindingLease, i32> {
    let root = with_registry(|registry| -> Result<PipelineRootLease, i32> {
        let index = registry
            .root(device, device_cookie, storage, cookie)
            .ok_or(E_INVALIDARG)?;
        let slot = &mut registry.roots[index];
        let references = slot.references.checked_add(1).ok_or(BUSY)?;
        slot.references = references;
        Ok(PipelineRootLease {
            index,
            identity: RootIdentity {
                device,
                device_cookie,
                storage,
                cookie,
            },
            adapter: slot.adapter,
            owner: slot.owner,
            flags: slot.flags,
            plan: if slot.wide.address!=0{slot.wide.argument_plan()}else{slot.plan},
            wide:slot.wide,
            mapping:root_projection::Mapping::EMPTY,
            owned_layout:false,
        })
    })?;
    let status = unsafe { ql_dx12_native_parent_status(root.adapter) };

    if status < 0 {
        release_pipeline_root(root);
        return Err(status);
    }

    Ok(EmptyRootBindingLease { root })
}

pub fn release_empty_root_binding(lease: EmptyRootBindingLease) {
    release_pipeline_root(lease.root);
}

#[cfg(test)]
mod srv_layout_tests {
    use super::*;
    use crate::shader_native_contract::{NativeSrvLayout, NativeSrvLayouts};
    fn frame(ranges:&[(u8,u8,u8,u16,u8)])->NativeSrvLayouts {
        let mut f=NativeSrvLayouts::EMPTY;
        f.count=ranges.len() as u32;
        for (out,&(binding,first,count,stride,format)) in f.ranges.iter_mut().zip(ranges) {
            *out=NativeSrvLayout{binding,first,count,stride,format,reserved:0};
        }
        f
    }
    #[test]
    fn stage_states_follow_only_the_consumed_elements() {
        let mut layouts=SrvLayoutSet::EMPTY;
        layouts.append(&frame(&[(3,64,64,12,0),(3,0,64,4,0)]),SRV_NON_PIXEL_READ).unwrap();
        layouts.append(&frame(&[(3,32,32,4,0)]),SRV_PIXEL_READ).unwrap();
        for element in 0..128 {
            let r=layouts.get(3,element).unwrap();
            assert_eq!(r.stride,if element<64{4}else{12});
            assert_eq!(r.states,SRV_NON_PIXEL_READ|if (32..64).contains(&element){SRV_PIXEL_READ}else{0});
        }
        assert!(layouts.get(2,0).is_none());
        assert!(layouts.get(3,128).is_none());
        assert!(layouts.get(4,0).is_none());
    }
    #[test]
    fn incompatible_overlaps_leave_the_existing_plan_intact() {
        let mut layouts=SrvLayoutSet::EMPTY;
        layouts.append(&frame(&[(1,0,64,4,0)]),SRV_NON_PIXEL_READ).unwrap();
        for candidate in [frame(&[(1,63,2,12,0)]),frame(&[(1,63,1,0,42)])] {
            assert_eq!(layouts.append(&candidate,SRV_PIXEL_READ),Err(E_INVALIDARG));
            assert_eq!(layouts.count,1);
            assert_eq!(layouts.get(1,63).unwrap().stride,4);
            assert_eq!(layouts.get(1,63).unwrap().states,SRV_NON_PIXEL_READ);
            assert!(layouts.get(1,64).is_none());
        }
        assert_eq!(layouts.append(&frame(&[(2,0,4,4,0),(2,3,2,12,0)]),SRV_PIXEL_READ),Err(E_INVALIDARG));
        assert_eq!(layouts.count,1);
    }
    #[test]
    fn image_and_buffer_namespaces_keep_independent_element_states(){
        let mut images=frame(&[(1,0,64,0,0)]);
        images.ranges[0].reserved=crate::shader_native_contract::SRV_LAYOUT_IMAGE;
        let buffers=frame(&[(65,64,64,12,0)]);
        let mut layouts=SrvLayoutSet::EMPTY;
        layouts.append(&images,SRV_PIXEL_READ).unwrap();
        layouts.append(&buffers,SRV_NON_PIXEL_READ).unwrap();
        assert_eq!(layouts.get(1,63).unwrap().states,SRV_PIXEL_READ);
        assert!(layouts.get(1,64).is_none());
        assert!(layouts.get(65,63).is_none());
        assert_eq!(layouts.get(65,64).unwrap().stride,12);
        assert_eq!(layouts.get(65,64).unwrap().states,SRV_NON_PIXEL_READ);
        assert_eq!(layouts.append(&frame(&[(1,0,64,0,0)]),SRV_NON_PIXEL_READ),Err(E_INVALIDARG));
        assert_eq!(layouts.count,2);
    }
    #[test]
    fn texel_ranges_keep_formats_and_stage_states_through_graphics_rebasing(){
        let mut typed=frame(&[(193,16,16,0,41),(193,32,16,0,42)]);
        typed.version=crate::shader_native_contract::RESOURCE_LAYOUT_VERSION;
        for r in &mut typed.ranges[..2]{r.reserved=crate::shader_native_contract::SRV_LAYOUT_TEXEL;}
        let mut layouts=SrvLayoutSet::EMPTY;
        layouts.append_namespaces(&typed,SRV_NON_PIXEL_READ,2).unwrap();
        layouts.append_namespaces(&typed,SRV_PIXEL_READ,2).unwrap();
        layouts.append_namespaces(&frame(&[(1,48,16,12,0)]),SRV_NON_PIXEL_READ,2).unwrap();
        for element in 16..48{
            let r=layouts.get(193,element).unwrap();
            assert_eq!(r.format,if element<32{41}else{42});
            assert_eq!(r.stride,0);
            assert_eq!(r.states,SRV_NON_PIXEL_READ|SRV_PIXEL_READ);
        }
        assert!(layouts.get(193,15).is_none());
        assert!(layouts.get(193,48).is_none());
        assert_eq!(layouts.get(65,48).unwrap().stride,12);
        assert!(layouts.get(65,32).is_none());
        assert_eq!(layouts.append_namespaces(&frame(&[(1,16,1,4,0)]),SRV_PIXEL_READ,2),Err(E_INVALIDARG));
        assert_eq!(typed.ranges[0].binding,193);
    }
    #[test]
    fn typed_texel_metadata_requires_its_physical_namespace_and_current_contract(){
        let mut typed=frame(&[(255,0,128,0,43)]);
        typed.version=crate::shader_native_contract::RESOURCE_LAYOUT_VERSION;
        typed.ranges[0].reserved=crate::shader_native_contract::SRV_LAYOUT_TEXEL;
        assert!(typed.valid());
        for binding in [0,63,64,127,128,191]{let mut wrong=typed;wrong.ranges[0].binding=binding;assert!(!wrong.valid());}
        let mut legacy=typed;legacy.version=crate::shader_native_contract::SRV_LAYOUT_VERSION;assert!(!legacy.valid());
        let mut bad_stride=typed;bad_stride.ranges[0].stride=4;assert!(!bad_stride.valid());
        let mut bad_format=typed;bad_format.ranges[0].format=28;assert!(!bad_format.valid());
    }
    #[test]
    fn writable_ranges_merge_access_without_restricting_unrelated_vector_elements(){
        use crate::shader_native_contract::{RESOURCE_LAYOUT_VERSION,UAV_LAYOUT_RAW,UAV_LAYOUT_TEXEL,RESOURCE_ACCESS_READ as READ,RESOURCE_ACCESS_WRITE as WRITE,RESOURCE_ACCESS_ATOMIC as ATOMIC};
        let mut read=frame(&[(65,0,2,0,41),(65,2,2,0,42),(1,4,2,0,0),(1,6,2,16,0)]);
        read.version=RESOURCE_LAYOUT_VERSION;
        for r in &mut read.ranges[..2]{r.reserved=UAV_LAYOUT_TEXEL|READ;}
        for r in &mut read.ranges[2..4]{r.reserved=UAV_LAYOUT_RAW|READ;}
        let mut write=read;for r in &mut write.ranges[..4]{r.reserved|=WRITE;}
        write.ranges[1].reserved|=ATOMIC;write.ranges[3].reserved|=ATOMIC;
        assert!(read.valid() && write.valid());
        let mut layouts=SrvLayoutSet::EMPTY;
        layouts.append_namespaces(&read,SRV_PIXEL_READ,0).unwrap();
        layouts.append_namespaces(&write,SRV_NON_PIXEL_READ,0).unwrap();
        assert_eq!(layouts.get(65,0).unwrap().flags,UAV_LAYOUT_TEXEL|READ|WRITE);
        assert_eq!(layouts.get(65,2).unwrap().flags,UAV_LAYOUT_TEXEL|READ|WRITE|ATOMIC);
        assert_eq!(layouts.get(1,7).unwrap().stride,16);
        for (b,e) in [(65,0),(65,3),(1,4),(1,7)]{assert_eq!(layouts.get(b,e).unwrap().states,8);}
        assert!(layouts.get(65,4).is_none());assert!(layouts.get(1,3).is_none());
        let mut bad=read;bad.ranges[0].reserved|=ATOMIC;assert!(!bad.valid());
        bad=read;bad.ranges[0].reserved|=0x800;assert!(!bad.valid());
        bad=read;bad.version=1;assert!(!bad.valid());
    }
    #[test]
    fn graphics_rebase_preserves_original_maps_and_exact_stage_states(){
        let buffers=frame(&[(1,64,64,12,0)]);
        let mut images=frame(&[(1,0,64,0,0)]);images.ranges[0].reserved=crate::shader_native_contract::SRV_LAYOUT_IMAGE;
        for reverse in [false,true]{
            let mut layouts=SrvLayoutSet::EMPTY;
            if reverse{layouts.append_namespaces(&images,SRV_PIXEL_READ,2).unwrap();}
            layouts.append_namespaces(&buffers,SRV_NON_PIXEL_READ,2).unwrap();
            if !reverse{layouts.append_namespaces(&images,SRV_PIXEL_READ,2).unwrap();}
            assert_eq!(layouts.get(65,127).unwrap().stride,12);
            assert_eq!(layouts.get(65,127).unwrap().states,SRV_NON_PIXEL_READ);
            assert_eq!(layouts.get(1,63).unwrap().states,SRV_PIXEL_READ);
            assert!(layouts.get(1,64).is_none());assert!(layouts.get(65,63).is_none());
            let overlap=frame(&[(1,63,2,12,0)]);
            assert_eq!(layouts.append_namespaces(&overlap,SRV_NON_PIXEL_READ,2),Err(E_INVALIDARG));
            assert_eq!(layouts.count,2);
        }
        assert_eq!(buffers.ranges[0].binding,1);
        assert_eq!(images.ranges[0].binding,1);
    }
    #[test]
    fn rebased_shared_buffers_combine_only_their_consumed_stage_states(){
        let buffers=frame(&[(1,64,64,0,42)]);let mut layouts=SrvLayoutSet::EMPTY;
        layouts.append_namespaces(&buffers,SRV_NON_PIXEL_READ,2).unwrap();
        layouts.append_namespaces(&buffers,SRV_PIXEL_READ,2).unwrap();
        let r=layouts.get(65,64).unwrap();assert_eq!(r.format,42);assert_eq!(r.states,SRV_PIXEL_READ|SRV_NON_PIXEL_READ);
        assert!(!layouts.contains_binding(1));assert!(layouts.contains_binding(65));
    }
    #[test]
    fn equivalent_declarations_merge_without_consuming_stage_slots() {
        let mut layouts=SrvLayoutSet::EMPTY;
        let split=frame(&[(63,64,64,12,0),(63,0,64,12,0)]);
        for _ in 0..8 {layouts.append(&split,SRV_PIXEL_READ).unwrap();}
        layouts.append(&frame(&[(63,0,128,12,0)]),SRV_PIXEL_READ).unwrap();
        assert_eq!(layouts.count,1);
        assert_eq!(layouts.stages[0].count,1);
        assert_eq!(layouts.stages[0].ranges[0].count,128);
        assert_eq!(layouts.get(63,127).unwrap().stride,12);
        let mut invalid=split;invalid.ranges[0].reserved=1;
        assert_eq!(layouts.append(&invalid,SRV_PIXEL_READ),Err(E_INVALIDARG));
        assert_eq!(layouts.count,1);
    }
}

unsafe extern "C" {
#[allow(dead_code)] // Owner visitors are unused by standalone header generators.
 fn ql_dx12_vk_layout_owned_null_buffer(owner:usize)->usize;
#[allow(dead_code)] // Owner visitors are unused by standalone header generators.
 fn ql_dx12_buffer_memory_allocation(owner:usize,bytes:*mut u64,memory_type:*mut u32)->i32;
}
// Caller holds the common policy lock and a live root/pipeline generation.
// These accessors read immutable owner facts,with no Vulkan or runtime callback.
#[allow(dead_code)] // Owner visitors are unused by standalone header generators.
unsafe fn visit_layout_allocation(owner:usize,visit:&mut impl FnMut(u32,u64)->Result<(),i32>)->Result<(),i32>{
 let buffer=unsafe{ql_dx12_vk_layout_owned_null_buffer(owner)};if buffer==0{return Ok(());}
 let mut bytes=0;let mut memory_type=0;
 if unsafe{ql_dx12_buffer_memory_allocation(buffer,&mut bytes,&mut memory_type)}==0 || bytes==0{return Err(E_FAIL);}
 visit(memory_type,bytes)
}
#[allow(dead_code)] // Owner visitors are unused by standalone header generators.
pub(crate) unsafe fn visit_root_allocations_locked(adapter:usize,mut visit:impl FnMut(u32,u64)->Result<(),i32>)->Result<(),i32>{
 let registry=unsafe{&*REGISTRY.0.get()};
 for root in registry.roots.iter().filter(|root|root.state==State::Live && root.adapter==adapter){unsafe{visit_layout_allocation(root.owner,&mut visit)}?;}
 Ok(())
}
impl PipelineRootLease {
#[allow(dead_code)] // Owner visitors are unused by standalone header generators.
 pub(crate) unsafe fn visit_owned_allocation_locked(&self,visit:&mut impl FnMut(u32,u64)->Result<(),i32>)->Result<(),i32>{
  if self.owned_layout{unsafe{visit_layout_allocation(self.owner,visit)}?;}Ok(())
 }
}
