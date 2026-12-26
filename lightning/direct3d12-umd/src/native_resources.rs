//! Module: lightning.direct3d12_umd.native_resources
//! Purpose: Own experimental committed buffer/heap storage and real mapping lifetime.
//! Created: 2026-10-24
//! Architecture: Genuine WDK types stay in C. This private ownership subset uses
//! actual selected backend buffers, logical host memory classification and native
//! device child claims. Opt-in R0 profile4 binds actual exported backing to a WDDM allocation; residency and GPU VA remain incomplete.
use crate::native_objects::{self, ExternalChildLease, PairedBacking, STORAGE_BYTES};
use crate::native_transfer::TransferResult;
use crate::resources::{self, BufferResult};
use core::cell::UnsafeCell;
pub use lightning_contracts::allocation as shared_allocation_contract;
#[path="native_sparse_buffers.rs"]
pub mod sparse_buffers;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_validate_native_buffer_share_allocation(
    allocation: *const shared_allocation_contract::NativeBufferAllocationDesc,
) -> u32 {
    if allocation.is_null() { 0 } else { u32::from(unsafe { &*allocation }.valid()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_validate_native_image_share_allocation(
    allocation:*const shared_allocation_contract::NativeImageAllocationDesc,
)->u32 {
    if allocation.is_null(){0}else{u32::from(unsafe{&*allocation}.valid())}
}

pub const HEAP_ALIGNMENT: u64 = 64 << 10;
pub const MEMORY_L0: u32 = 0;
pub const MEMORY_L1: u32 = 1;
pub const CPU_NOT_AVAILABLE: u32 = 0;
pub const CPU_WRITE_COMBINE: u32 = 1;
pub const CPU_WRITE_BACK: u32 = 2;
pub const HEAP_BUFFERS: u32 = 4;
pub const HEAP_RT_DS:u32=0x20;
pub const HEAP_NON_RT_DS:u32=2;
pub const HEAP_TEXTURES:u32=HEAP_RT_DS|HEAP_NON_RT_DS;
pub const MSAA_HEAP_ALIGNMENT:u64=4<<20;
pub const RESOURCE_BUFFER: u32 = 1;
pub const ROW_MAJOR: u32 = 1;
pub const INDEX_BUFFER: u32 = 0x2;
pub const VERTEX_BUFFER: u32 = 0x1;
pub const NON_PIXEL_SHADER_RESOURCE: u32 = 0x40;
pub const PIXEL_SHADER_RESOURCE: u32 = 0x80;
pub const UNORDERED_ACCESS: u32 = 0x8;
pub const STREAM_OUT:u32=0x100;
pub const SHADER_RESOURCE_FLAG: u32 = 0x10;
pub const GENERIC_READ: u32 = 0xAC3;
pub const COPY_DEST: u32 = 0x400;
pub const COPY_SOURCE: u32 = 0x800;
/// Buffer COMMON promotions are stateless GPU accesses, not CPU fence waits.
/// Only roles with actual selected backend execution are admitted here.
pub fn promotable_buffer_state(state: u32) -> bool {
    state != 0 && (state == COPY_DEST || state == UNORDERED_ACCESS || state==STREAM_OUT || state & !GENERIC_READ == 0)
}
pub fn buffer_state_allows(kind: u32, state: u32, needed: u32) -> bool {
    if !promotable_buffer_state(needed) {
        return false;
    }
    if state == 0 {
        return kind == resources::DEFAULT;
    }
    if needed == COPY_DEST || needed == UNORDERED_ACCESS || needed==STREAM_OUT {
        state == needed
    } else {
        state & needed == needed
    }
}
pub const PAIR_CAPACITY: usize = resources::BUFFER_CAPACITY;
const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;
const E_OUTOFMEMORY: i32 = 0x8007_000Eu32 as i32;
const E_FAIL: i32 = 0x8000_4005u32 as i32;
const BUSY: i32 = 0x887A_000Au32 as i32;
const MAX_MAP_REFERENCES: u32 = 1024;

macro_rules! record {
    ($name:ident,$visit:ident,$($field:ident:$kind:ident),*$(,)?) => {
        #[repr(C)] #[derive(Clone,Copy,Default)]
        pub struct $name { $(pub $field:$kind,)* }
        pub fn $visit(mut output:impl FnMut(&str,&str,usize)) {
            $(output(stringify!($field),stringify!($kind),core::mem::offset_of!($name,$field));)*
        }
    };
}
record! {Shape,visit_shape,
    heap_bytes: u64, alignment: u64, width: u64,
    memory_pool: u32, cpu_page: u32, heap_flags: u32, creation_node: u32, visible_node: u32,
    resource_type: u32, height: u32, depth: u32, mips: u32, format: u32, samples: u32, quality: u32,
    layout: u32, resource_flags: u32, initial_state: u32, row_layout: u32, reuse: u32
}
record! {Created,visit_created,heap_cookie: u64, resource_cookie: u64}
record! {Extent,visit_extent,heap_bytes: u64, resource_bytes: u64}
record! {AllocationRequirements,visit_allocation_requirements,bytes: u64, alignment: u64}
// Immutable exact-generation geometry. The KMT handle is the real retained
// association (zero in older private profiles that never registered one).
record! {Reflection,visit_reflection,bytes: u64, alignment: u64, resource_bytes: u64, allocation: u32, layout: u32, offset: u64, row_pitch: u64, depth_pitch: u64}

/// Called only while native_objects::with_device_admission holds the shared
/// policy lock. No callback, backend operation or recursive registry lock.
pub unsafe fn reflection_locked(
    device: usize,
    cookie: u64,
    resource: usize,
    resource_cookie: u64,
    subresource: u32,
) -> Option<Result<Reflection, i32>> {
    let registry = unsafe { &*REGISTRY.0.get() };
    let pair = registry.pairs.iter().find(|p| {
        p.state == State::Live
            && p.device == device
            && p.device_cookie == cookie
            && p.resource == resource
            && p.claim.resource_cookie == resource_cookie
    })?;
    Some(if subresource != 0 {
        Err(E_INVALIDARG)
    } else if pair.operating {
        Err(BUSY)
    } else {
        Ok(Reflection {
            bytes: if pair.parent.is_some(){(pair.resource_bytes+HEAP_ALIGNMENT-1)&!(HEAP_ALIGNMENT-1)}else{pair.heap_bytes},
            alignment: HEAP_ALIGNMENT,
            resource_bytes: pair.resource_bytes,
            allocation: unsafe { ql_dx12_wddm_image_allocation(pair.wddm_owner) },
            layout: ROW_MAJOR,
            offset: pair.base_offset,
            row_pitch: pair.resource_bytes,
            depth_pitch: pair.resource_bytes,
        })
    })
}
#[derive(Clone, Copy)]
pub struct Plan {
    pub kind: u32,
    pub pool: u32,
    pub required_properties: u32,
    pub heap_bytes: u64,
    pub resource_bytes: u64,
    pub mappable: bool,
}
/// Admit a committed, offset-zero copy buffer pair only. Logical host pool/cache
/// classification is selected using actual Vulkan evidence in the owning backend.
/// Profile4 additionally associates exported backing with a device-owned WDDM allocation; Windows segment/cache semantics remain incomplete.
pub fn plan(s: &Shape) -> Option<Plan> {
    plan_with_limit(s, resources::MAX_BUFFER_BYTES)
}
fn plan_with_limit(s: &Shape, maximum: u64) -> Option<Plan> {
    let rounded = s.width.checked_add(HEAP_ALIGNMENT - 1)? & !(HEAP_ALIGNMENT - 1);
    if s.width == 0
        || s.heap_bytes == 0
        || s.heap_bytes > maximum
        || s.heap_bytes != rounded
        || !matches!(s.alignment, 0 | HEAP_ALIGNMENT)
        || s.heap_flags != HEAP_BUFFERS
        || s.creation_node > 1
        || s.visible_node > 1
        || s.resource_type != RESOURCE_BUFFER
        || s.height != 1
        || s.depth != 1
        || s.mips != 1
        || s.format != 0
        || s.samples != 1
        || s.quality != 0
        || s.layout != ROW_MAJOR
        || s.resource_flags & !SHADER_RESOURCE_FLAG != 0
        || s.row_layout != 0
        || s.reuse != 0
        || !matches!(s.initial_state, COPY_DEST | COPY_SOURCE | GENERIC_READ)
    {
        return None;
    }
    let (kind, required_properties, mappable) = match (s.memory_pool, s.cpu_page) {
        (MEMORY_L1, CPU_NOT_AVAILABLE) if s.initial_state != GENERIC_READ => {
            (resources::DEFAULT, 0, false)
        }
        (MEMORY_L0, CPU_WRITE_BACK) => (
            if s.initial_state == COPY_SOURCE || s.initial_state == GENERIC_READ {
                resources::UPLOAD
            } else {
                resources::READBACK
            },
            resources::HOST_CACHED,
            true,
        ),
        _ => return None,
    };
    Some(Plan {
        kind,
        pool: s.memory_pool,
        required_properties,
        heap_bytes: s.heap_bytes,
        resource_bytes: s.width,
        mappable,
    })
}

/// Public committed DEFAULT buffers may start in a legal supported read-state
/// combination or exclusive UAV write state. Normalize only admission of the
/// same selected backing; the exact original state is retained by each Pair.
/// The frozen private v1 planner and its wire shape remain unchanged.
fn public_plan(shape:&Shape)->Option<Plan>{
    let rounded=shape.width.checked_add(HEAP_ALIGNMENT-1)? & !(HEAP_ALIGNMENT-1);
    if shape.heap_bytes<rounded || shape.heap_bytes>resources::NATIVE_MAX_ALLOCATION_BYTES || shape.heap_bytes%HEAP_ALIGNMENT!=0{return None;}
    let mut geometry=*shape;geometry.heap_bytes=rounded;
    let mut plan=public_plan_exact(&geometry)?;
    plan.heap_bytes=shape.heap_bytes;
    Some(plan)
}
fn public_plan_exact(shape: &Shape) -> Option<Plan> {
    if shape.memory_pool == MEMORY_L0 && shape.cpu_page == CPU_WRITE_COMBINE {
        // UPLOAD backing remains GPU-read-only. Keep the caller's exact read
        // state in Pair; normalize only the existing geometry admission.
        if shape.initial_state == 0 || shape.initial_state & !GENERIC_READ != 0 {
            return None;
        }
        let mut admission = *shape;
        admission.cpu_page = CPU_WRITE_BACK;
        admission.initial_state = COPY_SOURCE;
        let mut plan = plan_with_limit(&admission, resources::NATIVE_MAX_ALLOCATION_BYTES)?;
        plan.required_properties = resources::REQUIRE_WRITE_COMBINED;
        return Some(plan);
    }
    if matches!(shape.memory_pool,MEMORY_L0|MEMORY_L1) && shape.cpu_page == CPU_NOT_AVAILABLE {
        let state = shape.initial_state;
        if state == 0 || state == COPY_DEST || state == UNORDERED_ACCESS || state==STREAM_OUT || (state & !GENERIC_READ == 0) {
            let mut admission = *shape;
            admission.initial_state = COPY_DEST;
            admission.memory_pool = MEMORY_L1;
            let mut plan=plan_with_limit(&admission, resources::NATIVE_MAX_ALLOCATION_BYTES)?;
            plan.pool=shape.memory_pool;
            return Some(plan);
        }
    }
    plan_with_limit(shape, resources::NATIVE_MAX_ALLOCATION_BYTES)
}

/// Heap-only requests have no resource fields. The internal buffer supplies
/// physical backing; it does not publish a synthetic runtime resource key.
fn heap_plan(shape:&Shape)->Option<Plan>{
    if shape.width!=0 || shape.resource_type!=0 || shape.height!=0 || shape.depth!=0 || shape.mips!=0 || shape.format!=0 || shape.samples!=0 || shape.quality!=0 || shape.layout!=0 || shape.resource_flags!=0 || shape.initial_state!=0 || shape.row_layout!=0 || shape.reuse!=0{return None;}
    let texture=matches!(shape.heap_flags,HEAP_RT_DS|HEAP_NON_RT_DS|HEAP_TEXTURES);
    if texture && (!matches!(shape.memory_pool,MEMORY_L0|MEMORY_L1) || shape.cpu_page!=CPU_NOT_AVAILABLE || !matches!(shape.alignment,0|HEAP_ALIGNMENT|MSAA_HEAP_ALIGNMENT)){return None;}
    let mut admission=*shape;if texture{admission.heap_flags=HEAP_BUFFERS;admission.alignment=HEAP_ALIGNMENT;}
    admission.width=shape.heap_bytes;admission.resource_type=RESOURCE_BUFFER;admission.height=1;admission.depth=1;admission.mips=1;admission.samples=1;admission.layout=ROW_MAJOR;admission.initial_state=COPY_DEST;
    if admission.cpu_page == CPU_WRITE_COMBINE { admission.initial_state = GENERIC_READ; }
    public_plan(&admission)
}

fn reserved_plan(shape:&Shape)->Option<Plan>{
    if shape.reuse!=0{return None;}
    let mut admission=*shape;
    admission.heap_bytes=shape.width.checked_add(HEAP_ALIGNMENT-1)? & !(HEAP_ALIGNMENT-1);
    admission.alignment=HEAP_ALIGNMENT;admission.memory_pool=MEMORY_L1;
    admission.cpu_page=CPU_NOT_AVAILABLE;admission.heap_flags=HEAP_BUFFERS;
    public_plan(&admission)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_resources_reserved_valid(device:usize,cookie:u64,shape:*const Shape)->u8{
    if shape.is_null() || reserved_plan(unsafe{&*shape}).is_none(){return 0;}
    matches!(native_objects::wddm_resource_callbacks(device,cookie),Ok(Some((_,c))) if c.reserve_gpuva!=0 && c.free_gpuva!=0).into()
}

unsafe extern "C" {
    fn ql_dx12_native_full_heap_buffer_create(adapter:usize,kind:u32,bytes:u64,required:u32,pool:u32,output:*mut BufferResult,shared:*mut u32)->i32;
    fn ql_dx12_native_allocation_pending_locked(device:usize,cookie:u64,allocation:u32,queued:u8)->u8;fn ql_dx12_wddm_reserve_resource(callbacks:*const native_objects::WddmResourceCallbacks,runtime:usize,bytes:u64,output:*mut usize)->i32;}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_resources_reserve(device:usize,cookie:u64,resource:usize,shape:*const Shape,output:*mut Created)->i32{
    if shape.is_null() || output.is_null(){return E_INVALIDARG;}
    let shape=unsafe{shape.read()};let Some(plan)=reserved_plan(&shape) else{return E_INVALIDARG;};
    let (runtime,callbacks)=match native_objects::wddm_resource_callbacks(device,cookie){
        Ok(Some((r,c))) if c.reserve_gpuva!=0 && c.free_gpuva!=0=>(r,c),
        Ok(_)=>return 0x8000_4002u32 as i32,Err(status)=>return status,
    };
    let claim=match native_objects::claim_buffer_alias(device,cookie,resource){Ok(c)=>c,Err(status)=>return status};
    let index=with_registry(|r|{
        let index=r.pairs.iter().position(|p|p.state==State::Vacant)?;
        r.pairs[index]=Pair{state:State::Creating,device,device_cookie:cookie,resource,claim,
            heap_bytes:plan.heap_bytes,resource_bytes:plan.resource_bytes,initial_state:shape.initial_state,kind:plan.kind,reserved:true,..Pair::vacant()};Some(index)
    });
    let Some(index)=index else{release_claim(claim);return E_OUTOFMEMORY;};
    let mut owner=0;let mut status=unsafe{ql_dx12_wddm_reserve_resource(&callbacks,runtime,plan.heap_bytes,&mut owner)};
    with_registry(|r|r.pairs[index].wddm_owner=owner);
    if status>=0{status=native_objects::ql_dx12_native_external_child_publish(claim.child);}
    if status<0{
        let p=with_registry(|r|{let p=&mut r.pairs[index];p.state=State::Rollback;p.original_error=status;p.operating=true;*p});
        let _=cleanup(index,p);return status;
    }
    with_registry(|r|r.pairs[index].state=State::Live);
    unsafe{output.write(Created{heap_cookie:0,resource_cookie:claim.resource_cookie});}0
}

/// Reconstruct only scalar native buffer facts. This neither imports memory nor
/// creates OS handles; sizing and opening use the same original heap/view shape.
pub fn shared_buffer_description(
    description: &shared_allocation_contract::NativeBufferAllocationDesc,
    initial_state: u32,
) -> Option<(Shape,resources::BufferSharedAllocation)> {
    if !description.valid() { return None; }
    let n=&description.native;
    let mut shape=Shape {
        heap_bytes:n.heap_bytes,alignment:n.alignment,width:n.width,
        memory_pool:n.memory_pool,cpu_page:n.cpu_page,heap_flags:n.heap_flags,
        creation_node:n.creation_node,visible_node:n.visible_node,
        resource_flags:n.resource_flags,..Shape::default()
    };
    let plan=if n.width==0 {
        heap_plan(&shape)?
    } else {
        shape.resource_type=RESOURCE_BUFFER;shape.height=1;shape.depth=1;
        shape.mips=1;shape.samples=1;shape.layout=ROW_MAJOR;shape.initial_state=initial_state;
        public_plan(&shape)?
    };
    if plan.kind!=n.buffer_kind { return None; }
    Some((shape,resources::BufferSharedAllocation {
        byte_size:n.heap_bytes,allocation_size:n.allocation_size,kind:n.buffer_kind,
        memory_type_index:n.memory_type_index,usage:n.buffer_usage,allocation_flags:if n.version==shared_allocation_contract::NATIVE_BUFFER_SHARE_REUSABLE_VERSION{n.reserved}else{0},
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_resources_decode_open_buffer(
    device:usize,cookie:u64,
    description:*const shared_allocation_contract::NativeBufferAllocationDesc,
    initial_state:u32,shape:*mut Shape,facts:*mut resources::BufferSharedAllocation,
) -> i32 {
    if description.is_null() || shape.is_null() || facts.is_null() {return E_INVALIDARG;}
    match native_objects::wddm_resource_callbacks(device,cookie) {
        Ok(Some((_,callbacks))) if callbacks.register_buffers!=0 => (),
        Ok(_) => return 0x8000_4002u32 as i32,
        Err(status) => return status,
    }
    let description=unsafe{description.read()};
    let Some((decoded,allocation))=shared_buffer_description(&description,initial_state) else {return E_INVALIDARG;};
    unsafe{shape.write(decoded);facts.write(allocation);}
    0
}
/// Reconstruct scalar texture facts without Vulkan/OS allocation. The original
/// resource description is retained; the runtime supplies this open's initial state.
pub fn shared_image_description(description:&shared_allocation_contract::NativeImageAllocationDesc,
    initial_state:u32)->Option<(crate::native_images::HeapShape,crate::native_images::ImageShape,crate::native_images::ImageSharedAllocation)> {
    use crate::native_images::{self,HeapShape,ImageShape,ImageSharedAllocation};
    if !description.valid(){return None;}
    let n=&description.native;
    let heap=HeapShape {byte_size:n.heap_bytes,alignment:n.alignment,memory_pool:n.memory_pool,cpu_page:n.cpu_page,
        heap_flags:n.heap_flags,creation_node:n.creation_node,visible_node:n.visible_node,reserved:0};
    let shape=ImageShape {width:n.width,resource_type:n.resource_type,height:n.height,depth_or_array:n.depth_or_array,
        mip_levels:n.mip_levels,format:n.format,sample_count:n.sample_count,sample_quality:n.sample_quality,
        layout:n.layout,resource_flags:n.resource_flags,initial_state,row_layout:0,reuse:0,reserved:0,linear_layout:n.linear_layout};
    let original=ImageShape {initial_state:n.initial_state,..shape};
    if !heap.supported() || !heap.accepts(&shape) || !shape.supported(native_images::IMAGE_LAYOUT_OPAQUE) ||
        !original.supported(native_images::IMAGE_LAYOUT_OPAQUE){return None;}
    let request=shape.request();
    let facts=ImageSharedAllocation {version:native_images::IMAGE_VERSION,size:core::mem::size_of::<ImageSharedAllocation>() as u32,
        allocation_size:description.allocation.bytes,linear_offset:n.linear_offset,row_pitch:n.row_pitch,
        depth_pitch:n.depth_pitch,array_pitch:n.array_pitch,width:n.width as u32,height:n.height,format:n.format,
        usage:n.image_usage,node_mask:1,resource_type:n.resource_type,array_layers:request.array_layers,depth:request.depth,
        sample_count:n.sample_count,linear_layout:n.linear_layout,mip_levels:n.mip_levels,memory_type_index:n.memory_type_index,
        vk_format:n.vk_format,vk_flags:n.vk_flags,vk_usage:n.vk_usage,reserved:0};
    if !facts.supported() || facts.usage!=request.usage{return None;}
    Some((heap,shape,facts))
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_resources_decode_open_image(device:usize,cookie:u64,
    description:*const shared_allocation_contract::NativeImageAllocationDesc,initial_state:u32,
    heap:*mut crate::native_images::HeapShape,shape:*mut crate::native_images::ImageShape,
    facts:*mut crate::native_images::ImageSharedAllocation)->i32 {
    if description.is_null() || heap.is_null() || shape.is_null() || facts.is_null(){return E_INVALIDARG;}
    match native_objects::wddm_resource_callbacks(device,cookie){Ok(Some(_))=>(),Ok(None)=>return 0x8000_4002u32 as i32,Err(status)=>return status}
    let description=unsafe{description.read()};
    let Some((h,s,f))=shared_image_description(&description,initial_state)else{return E_INVALIDARG;};
    unsafe{heap.write(h);shape.write(s);facts.write(f);}
    0
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_resources_open_image(device:usize,cookie:u64,heap:usize,resource:usize,
    runtime_resource:usize,description:*const shared_allocation_contract::NativeImageAllocationDesc,
    allocation:u32,kernel_resource:u32,initial_state:u32,output:*mut crate::native_images::Created)->i32 {
    if description.is_null() || runtime_resource==0 || allocation==0 || kernel_resource==0{return E_INVALIDARG;}
    let description=unsafe{description.read()};
    let Some((heap_shape,shape,facts))=shared_image_description(&description,initial_state)else{return E_INVALIDARG;};
    match native_objects::wddm_resource_callbacks(device,cookie){Ok(Some(_))=>(),Ok(None)=>return 0x8000_4002u32 as i32,Err(status)=>return status}
    let open=crate::native_images::OpenImage {blob:description.allocation.shared_id,allocation,kernel_resource,facts};
    unsafe{crate::native_images::images_create(device,cookie,heap,resource,runtime_resource,&heap_shape,&shape,output,Some(open))}
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_resources_valid_heap_shape(shape:*const Shape)->u8 {
    if shape.is_null(){0}else{heap_plan(unsafe{&*shape}).is_some().into()}
}

unsafe extern "C" {
    fn ql_dx12_wddm_bind_buffer(
        callbacks: *const native_objects::WddmResourceCallbacks,
        runtime: usize,
        blob: u32,
        bytes: u64,
        logical_bytes: u64,
        writable: u32,
        owner: *mut usize,
    ) -> i32;
    fn ql_dx12_wddm_bind_native_buffer(
        callbacks: *const native_objects::WddmResourceCallbacks, runtime: usize,
        runtime_resource: usize, blob: u32, shape: *const Shape,
        facts: *const resources::BufferSharedAllocation, writable: u32, owner: *mut usize,
    ) -> i32;
    fn ql_dx12_native_buffer_shared_allocation(
        adapter: usize, token: u64, output: *mut resources::BufferSharedAllocation,
    ) -> i32;
    fn ql_dx12_native_buffer_import(adapter:usize,blob:u32,facts:*const resources::BufferSharedAllocation,
        required_properties:u32,logical_pool:u32,output:*mut BufferResult)->i32;
    fn ql_dx12_wddm_open_native_buffer(callbacks:*const native_objects::WddmResourceCallbacks,
        runtime:usize,runtime_resource:usize,kernel_resource:u32,allocation:u32,bytes:u64,
        writable:u32,owner:*mut usize)->i32;
    fn ql_dx12_wddm_unbind_image(owner: usize) -> i32;
    fn ql_dx12_wddm_image_allocation(owner: usize) -> u32;
    fn ql_dx12_wddm_resource_gpuva(owner: usize) -> u64;
    fn ql_dx12_policy_lock();
    fn ql_dx12_policy_unlock();
    fn ql_dx12_native_external_child_publish(child: u64) -> i32;
    fn ql_dx12_native_external_child_release(child: u64) -> i32;
    fn ql_dx12_native_output_available(address: usize, bytes: usize) -> u8;
    fn ql_dx12_native_parent_status(parent: usize) -> i32;
    fn ql_dx12_native_parent_fault(parent: usize, status: i32) -> i32;
    fn ql_dx12_native_buffer_create(
        adapter: usize,
        kind: u32,
        bytes: u64,
        required_properties: u32,
        logical_pool: u32,
        result: *mut BufferResult,
        shared_id: *mut u32,
    ) -> i32;
    fn ql_dx12_native_heap_buffer_create(
        adapter: usize,
        kind: u32,
        bytes: u64,
        required_properties: u32,
        logical_pool: u32,
        result: *mut BufferResult,
        shared_id: *mut u32,
    ) -> i32;
    fn ql_dx12_native_heap_buffer_import(adapter:usize,blob:u32,facts:*const resources::BufferSharedAllocation,required:u32,pool:u32,output:*mut BufferResult)->i32;
    fn ql_dx12_native_buffer_destroy(adapter: usize, token: u64) -> i32;
    fn ql_dx12_native_buffer_release_for_sharing(adapter:usize,token:u64,result:*mut TransferResult)->i32;
    fn ql_dx12_native_buffer_initialize(
        adapter: usize,
        token: u64,
        result: *mut TransferResult,
    ) -> i32;
    fn ql_dx12_native_buffer_initialize_drain(
        adapter: usize,
        token: u64,
        result: *mut TransferResult,
    ) -> i32;
    fn ql_dx12_native_buffer_map(
        adapter: usize,
        token: u64,
        address: *mut *mut core::ffi::c_void,
    ) -> i32;
    fn ql_dx12_native_buffer_map_upload(
        adapter: usize,
        token: u64,
        address: *mut *mut core::ffi::c_void,
    ) -> i32;
    fn ql_dx12_native_buffer_map_readback_public(
        adapter: usize,
        token: u64,
        address: *mut *mut core::ffi::c_void,
    ) -> i32;
    fn ql_dx12_native_buffer_unmap(adapter: usize, token: u64) -> i32;
}
#[derive(Clone, Copy, PartialEq)]
enum State {
    Vacant,
    Creating,
    Live,
    Retiring,
    Rollback,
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
    mappable: bool,
    kind: u32,
    cpu_page: u32,
    references: u32,
    copy_references: u32,
    recording_references: u32,
    mapping_references: u32,
    reserved: bool,
    sparse: usize,
    heap_class: u32,
    va_offset: u64,
    placement_parent: Option<(usize,u64)>,
    pending_parent: Option<(usize,u64)>,
    pending_mapping: u64,
    descriptor_references: u32,
    exclusive_readback_write: bool,
    heap_bytes: u64,
    resource_bytes: u64,
    parent: Option<(usize,u64)>,
    base_offset: u64,
    initial_state: u32,
    submitted: bool,
    maps: u32,
    upload_read_map: bool,
    public_readback_map: bool,
    public_writer_references: u32,
    address: usize,
    initialization_pending: bool,
    original_error: i32,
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
            mappable: false,
            kind: 0,
            cpu_page: CPU_NOT_AVAILABLE,
            references: 0,
            copy_references: 0,
            recording_references: 0,
            mapping_references: 0,
            reserved: false,
            sparse: 0,
            heap_class: 0,
            va_offset: 0,
            placement_parent: None,
            pending_parent: None,
            pending_mapping: 0,
            descriptor_references: 0,
            exclusive_readback_write: false,
            heap_bytes: 0,
            resource_bytes: 0,
            parent: None,
            base_offset: 0,
            initial_state: 0,
            submitted: false,
            maps: 0,
            upload_read_map: false,
            public_readback_map: false,
            public_writer_references: 0,
            address: 0,
            initialization_pending: false,
            original_error: 0,
        }
    }
}
/// Captured GPUVAs retain their exact parent, not a second physical backing.
/// Resolve through that chain only while the existing policy/mapping gates hold.
fn current_pair(registry:&Registry,index:usize)->Result<Pair,i32>{
    let mut pair=registry.pairs[index];
    if pair.operating || pair.pending_mapping!=0{return Err(BUSY);}
    let mut root=pair;
    while let Some((parent,generation))=root.parent{
        root=registry.pairs[parent];
        assert!(root.state==State::Live && root.claim.resource_cookie==generation && root.references!=0,
            "captured address retains exact parent generation");
        if root.operating || root.pending_mapping!=0{return Err(BUSY);}
        pair.offered|=root.offered;
    }
    if pair.parent.is_some(){
        pair.token=root.token;pair.sparse=root.sparse;
        let offset=pair.va_offset.checked_sub(root.va_offset).ok_or(E_INVALIDARG)?;
        pair.base_offset=root.base_offset.checked_add(offset).ok_or(E_INVALIDARG)?;
        pair.placement_parent=root.placement_parent;
    }
    if let Some((index,generation))=pair.placement_parent {
        let heap=registry.pairs[index];
        assert!(heap.state==State::Live && heap.claim.heap_cookie==generation && heap.references!=0,
            "placed resources retain the exact physical allocation");
        if heap.operating{return Err(BUSY);}
        pair.offered|=heap.offered;
    }
    Ok(pair)
}
/// Caller holds the policy lock. These are immutable allocation facts, not
/// resource admission: offered/operating parents must remain identifiable.
#[allow(dead_code)]
pub(crate) unsafe fn token_names_allocation_locked(device:usize,cookie:u64,token:u64,allocation:u32)->bool {
    if token==0 || allocation==0{return false;}
    let r=unsafe{&*REGISTRY.0.get()};
    r.pairs.iter().any(|p|p.state==State::Live && p.device==device && p.device_cookie==cookie && sparse_buffers::token_matches_locked(*p,token) && {
        if p.sparse!=0{return unsafe{sparse_buffers::pair_names_locked(*p,allocation,0,p.heap_bytes)};}
        let owner=p.placement_parent.map_or(p.wddm_owner,|(i,g)|{
            let parent=r.pairs[i];assert!(parent.state==State::Live && parent.claim.heap_cookie==g);parent.wddm_owner
        });
        (unsafe{ql_dx12_wddm_image_allocation(owner)})==allocation
    })
}
/// The caller owns a retained logical identity and the policy lock. Resolve
/// captured GPUVA parents and current placement without hydrating GPU work.
unsafe fn retained_names_span_locked(index:usize,generation:u64,offset:u64,bytes:u64,allocation:u32)->bool{
    if allocation==0{return false;}
    let r=unsafe{&*REGISTRY.0.get()};let mut p=r.pairs[index];let start=p.va_offset;
    assert!(p.state==State::Live&&p.claim.resource_cookie==generation&&(p.references!=0||p.descriptor_references!=0));
    while let Some((index,generation))=p.parent{p=r.pairs[index];assert!(p.state==State::Live&&p.claim.resource_cookie==generation&&p.references!=0);}
    if p.sparse!=0{return unsafe{sparse_buffers::pair_names_locked(p,allocation,p.base_offset+start-p.va_offset+offset,bytes)};}
    let owner=p.placement_parent.map_or(p.wddm_owner,|(index,generation)|{let h=r.pairs[index];assert!(h.state==State::Live&&h.claim.heap_cookie==generation&&h.references!=0);h.wddm_owner});
    (unsafe{ql_dx12_wddm_image_allocation(owner)})==allocation
}
unsafe fn retained_names_allocation_locked(index:usize,generation:u64,allocation:u32)->bool{
    let bytes=unsafe{(*REGISTRY.0.get()).pairs[index].resource_bytes};unsafe{retained_names_span_locked(index,generation,0,bytes,allocation)}
}
fn deferred_backing(pair:&Pair)->bool{pair.reserved || pair.parent.is_some()}

fn resource_gpuva(pair:&Pair)->u64 {
    let base=unsafe{ql_dx12_wddm_resource_gpuva(pair.wddm_owner)};
    if base==0 {0}else{base.checked_add(pair.va_offset).unwrap_or(0)}
}
fn buffer_execution_state(pair: &Pair) -> u32 {
    if pair.kind == resources::DEFAULT && pair.submitted {
        0
    } else {
        pair.initial_state
    }
}
/// Caller holds the shared native policy lock and owns the exact GPU-use lease.
/// This is planning state for the next ordered Execute, never CPU readiness.
pub unsafe fn accept_buffer_use_locked(device: usize, cookie: u64, token: u64) {
    if token == 0 {
        return;
    }
    let r = unsafe { &mut *REGISTRY.0.get() };
    let pair = r
        .pairs
        .iter_mut()
        .find(|p| {
            p.state == State::Live
                && p.device == device
                && p.device_cookie == cookie
                && p.token == token
        })
        .expect("consumed buffer token retains its exact live device/resource generation");
    if pair.kind == resources::DEFAULT {
        pair.submitted = true;
    }
}
struct Registry {
    pairs: [Pair; PAIR_CAPACITY],
    next_mapping:u64,
}
struct Shared(UnsafeCell<Registry>);
// The common short policy lock protects this registry. Parent/native/backend
// hooks and actual Vulkan operations always execute after releasing the lock.
unsafe impl Sync for Shared {}
static REGISTRY: Shared = Shared(UnsafeCell::new(Registry {
    pairs: [Pair::vacant(); PAIR_CAPACITY],
    next_mapping:1,
}));
fn with_registry<T>(f: impl FnOnce(&mut Registry) -> T) -> T {
    unsafe {
        ql_dx12_policy_lock();
        let value = f(&mut *REGISTRY.0.get());
        ql_dx12_policy_unlock();
        value
    }
}
fn owned(r: &Registry, device: usize, cookie: u64, heap: usize, heap_cookie: u64) -> Option<usize> {
    r.pairs.iter().position(|p| {
        p.state == State::Live
            && p.device == device
            && p.device_cookie == cookie
            && p.heap == heap
            && p.claim.heap_cookie == heap_cookie
    })
}
fn release_claim(claim: ExternalChildLease) {
    assert_eq!(
        unsafe { ql_dx12_native_external_child_release(claim.child) },
        0,
        "owned native resource child"
    );
}
/// An initialization error is creation's observable failure. Cleanup may report
/// a later busy/drain failure, but must not replace that retained original cause.
fn cleanup_failure(pair: Pair, status: i32) -> i32 {
    if pair.original_error < 0 {
        pair.original_error
    } else {
        status
    }
}
fn cleanup(index: usize, pair: Pair) -> i32 {
    if let Some((parent,generation))=pair.parent {
        with_registry(|r|{let p=&mut r.pairs[parent];assert!(p.state==State::Live&&p.claim.resource_cookie==generation&&p.references!=0);p.references-=1;r.pairs[index]=Pair::vacant();});
        release_claim(pair.claim);
        return 0;
    }
    if pair.initialization_pending {
        let mut result = TransferResult::default();
        let status = unsafe {
            ql_dx12_native_buffer_initialize_drain(pair.claim.adapter, pair.token, &mut result)
        };
        // Negative work status may still grant cleanup after real safe drain or
        // confirmed loss. Counters alone never release uncertain initialization.
        if result.drain_complete != 1 || result.reserved != 0 {
            with_registry(|r| r.pairs[index].operating = false);
            return cleanup_failure(pair, if status < 0 { status } else { BUSY });
        }
        with_registry(|r| r.pairs[index].initialization_pending = false);
    }
    if pair.sparse!=0 {let status=sparse_buffers::drain(&pair);if status<0{with_registry(|r|r.pairs[index].operating=false);return cleanup_failure(pair,status);}}
    let unbound = unsafe { ql_dx12_wddm_unbind_image(pair.wddm_owner) };
    if unbound < 0 {
        with_registry(|r| r.pairs[index].operating = false);
        return cleanup_failure(pair, unbound);
    }
    with_registry(|r| r.pairs[index].wddm_owner = 0);
    let status = if pair.sparse!=0 {sparse_buffers::destroy(&pair)}else if pair.token == 0 || pair.reserved {
        0
    } else {
        unsafe { ql_dx12_native_buffer_destroy(pair.claim.adapter, pair.token) }
    };
    if status >= 0 {
        with_registry(|r| {
            for (parent,generation) in [pair.placement_parent,pair.pending_parent].into_iter().flatten() {
                let heap=&mut r.pairs[parent];
                assert!(heap.state==State::Live && heap.claim.heap_cookie==generation && heap.references!=0);
                heap.references-=1;
            }
            r.pairs[index]=Pair::vacant();
        });
        release_claim(pair.claim);
    } else {
        with_registry(|r| r.pairs[index].operating = false);
        return cleanup_failure(pair, status);
    }
    status
}

fn initialization_observed(status: i32, result: TransferResult) -> bool {
    status >= 0
        && result.attempted == 1
        && result.accepted == 1
        && result.reserved == 0
        && result.drain_complete == 0
        && result.submitted != 0
        && result.completed >= result.submitted
        && result.completed <= result.submitted
}

/// Drain explicit failed-create rollback records. RetireDevice calls this before
/// its child check, so temporarily busy cleanup cannot strand an invisible child.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_resources_collect(device: usize, cookie: u64) -> i32 {
    let mut result = 0;
    for index in 0..PAIR_CAPACITY {
        let pair = with_registry(|r| {
            let p = &mut r.pairs[index];
            if p.state != State::Rollback || p.device != device || p.device_cookie != cookie {
                return None;
            }
            if p.operating {
                result = BUSY;
                return None;
            }
            p.operating = true;
            Some(*p)
        });
        if let Some(pair) = pair {
            let status = cleanup(index, pair);
            if status < 0 {
                result = status;
            }
        }
    }
    result
}

fn alias_plan(parent: &Pair, shape: &Shape, offset: u64) -> Option<Plan> {
    if parent.state != State::Live
        || parent.operating
        || parent.offered
        || !matches!(parent.kind, resources::DEFAULT | resources::UPLOAD | resources::READBACK)
        || resource_gpuva(parent) == 0
        || offset % HEAP_ALIGNMENT != 0
        || offset
            .checked_add(shape.width)
            .is_none_or(|end| end > parent.resource_bytes)
        || shape.reuse != 1
    {
        return None;
    }
    let mut admission = *shape;
    admission.heap_bytes = shape.width.checked_add(HEAP_ALIGNMENT - 1)? & !(HEAP_ALIGNMENT - 1);
    admission.alignment = HEAP_ALIGNMENT;
    admission.heap_flags = HEAP_BUFFERS;
    admission.creation_node = 0;
    admission.visible_node = 0;
    admission.reuse = 0;
    admission.memory_pool = if parent.kind == resources::DEFAULT {
        MEMORY_L1
    } else {
        MEMORY_L0
    };
    admission.cpu_page = parent.cpu_page;
    let plan = public_plan(&admission)?;
    (plan.kind == parent.kind).then_some(plan)
}
fn alias_parent(
    r: &Registry,
    device: usize,
    cookie: u64,
    storage: usize,
    generation: u64,
) -> Option<usize> {
    r.pairs.iter().position(|p| {
        p.state == State::Live
            && p.device == device
            && p.device_cookie == cookie
            && p.resource == storage
            && p.claim.resource_cookie == generation
    })
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_resources_alias_valid(
    device: usize,
    cookie: u64,
    parent: usize,
    generation: u64,
    offset: u64,
    shape: *const Shape,
) -> i32 {
    if shape.is_null() {
        return 0;
    }
    let shape = unsafe { shape.read() };
    native_objects::with_device_admission(device, cookie, || {
        let r = unsafe { &*REGISTRY.0.get() };
        let index = alias_parent(r, device, cookie, parent, generation).ok_or(E_INVALIDARG)?;
        alias_plan(&r.pairs[index], &shape, offset)
            .ok_or(E_INVALIDARG)
            .map(|_| ())
    })
    .is_ok() as i32
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_resources_alias_create(
    device: usize,
    cookie: u64,
    parent: usize,
    generation: u64,
    offset: u64,
    resource: usize,
    shape: *const Shape,
    output: *mut Created,
) -> i32 {
    if shape.is_null() || output.is_null() {
        return E_INVALIDARG;
    }
    let shape = unsafe { shape.read() };
    let acquired = native_objects::with_device_admission(device, cookie, || {
        let r = unsafe { &mut *REGISTRY.0.get() };
        let index = alias_parent(r, device, cookie, parent, generation).ok_or(E_INVALIDARG)?;
        let p = &mut r.pairs[index];
        let plan = alias_plan(p, &shape, offset).ok_or(E_INVALIDARG)?;
        p.references = p.references.checked_add(1).ok_or(E_OUTOFMEMORY)?;
        Ok((index, *p, plan))
    });
    let (parent_index, parent, plan) = match acquired {
        Ok(v) => v,
        Err(e) => return e,
    };
    let claim = match native_objects::claim_buffer_alias(device, cookie, resource) {
        Ok(v) => v,
        Err(e) => {
            with_registry(|r| r.pairs[parent_index].references -= 1);
            return e;
        }
    };
    let index = with_registry(|r| {
        let index = r.pairs.iter().position(|p| p.state == State::Vacant)?;
        r.pairs[index] = Pair {
            state: State::Creating,
            device,
            device_cookie: cookie,
            resource,
            claim,
            token: parent.token,
            wddm_owner: parent.wddm_owner,
            kind: plan.kind,
            mappable: plan.mappable,
            cpu_page: parent.cpu_page,
            heap_bytes: parent.heap_bytes,
            resource_bytes: shape.width,
            parent: Some((parent_index, generation)),
            base_offset: parent.base_offset + offset,
            va_offset: parent.va_offset + offset,
            heap_class: parent.heap_class,
            initial_state: shape.initial_state,
            ..Pair::vacant()
        };
        Some(index)
    });
    let Some(index) = index else {
        release_claim(claim);
        with_registry(|r| r.pairs[parent_index].references -= 1);
        return E_OUTOFMEMORY;
    };
    let status = unsafe { ql_dx12_native_external_child_publish(claim.child) };
    if status < 0 {
        let p = with_registry(|r| {
            r.pairs[index].state = State::Rollback;
            r.pairs[index].operating = true;
            r.pairs[index]
        });
        let _ = cleanup(index, p);
        return status;
    }
    with_registry(|r| r.pairs[index].state = State::Live);
    unsafe {
        output.write(Created {
            heap_cookie: 0,
            resource_cookie: claim.resource_cookie,
        });
    }
    0
}

/// All pointers reference valid aligned immutable C snapshots/local outputs.
/// Runtime storage keys are atomically claimed before backend allocation. Caller
/// cookies are published only after actual allocation and fault-aware child commit.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_resources_create(
    device: usize,
    cookie: u64,
    heap: usize,
    resource: usize,
    shape: *const Shape,
    output: *mut Created,
) -> i32 {
    unsafe { create(device, cookie, heap, resource, shape, output, false, 0, None) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_resources_create_public(
    device: usize,
    cookie: u64,
    heap: usize,
    resource: usize,
    runtime_resource: usize,
    shape: *const Shape,
    output: *mut Created,
) -> i32 {
    unsafe { create(device, cookie, heap, resource, shape, output, true, runtime_resource, None) }
}
#[derive(Clone,Copy)]
struct OpenBuffer {
    blob:u32,allocation:u32,kernel_resource:u32,facts:resources::BufferSharedAllocation,
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_resources_open_buffer(
    device:usize,cookie:u64,heap:usize,resource:usize,runtime_resource:usize,
    description:*const shared_allocation_contract::NativeBufferAllocationDesc,
    allocation:u32,kernel_resource:u32,initial_state:u32,output:*mut Created,
)->i32 {
    if description.is_null() || allocation==0 || kernel_resource==0{return E_INVALIDARG;}
    let description=unsafe{description.read()};
    let Some((shape,facts))=shared_buffer_description(&description,initial_state) else{return E_INVALIDARG;};
    let opened=OpenBuffer{blob:description.allocation.shared_id,allocation,kernel_resource,facts};
    unsafe{create(device,cookie,heap,resource,&shape,output,true,runtime_resource,Some(opened))}
}
unsafe fn create(
    device: usize,
    cookie: u64,
    heap: usize,
    resource: usize,
    shape: *const Shape,
    output: *mut Created,
    public: bool,
    runtime_resource: usize,
    opened: Option<OpenBuffer>,
) -> i32 {
    if shape.is_null() || output.is_null() || (public && runtime_resource==0) {
        return E_INVALIDARG;
    }
    let shape_snapshot = unsafe { shape.read() };
    let heap_only=public && resource==0;
    let Some(plan) = (if heap_only {
        heap_plan(&shape_snapshot)
    } else if public {
        public_plan(&shape_snapshot)
    } else {
        plan(&shape_snapshot)
    }) else {
        return E_INVALIDARG;
    };
    let wddm = match native_objects::wddm_resource_callbacks(device, cookie) {
        Ok(Some((runtime, callbacks))) if callbacks.register_buffers != 0 => {
            Some((runtime, callbacks))
        }
        Ok(_) => None,
        Err(status) => return status,
    };
    if opened.is_some() && wddm.is_none(){return 0x8000_4002u32 as i32;}
    let claim =
        match if heap_only{native_objects::claim_buffer_heap(device,cookie,heap)}else{native_objects::claim_pair(device, cookie, heap, resource, PairedBacking::Buffer)} {
            Ok(claim) => claim,
            Err(status) => return status,
        };
    let index = with_registry(|r| {
        let index = r.pairs.iter().position(|p| p.state == State::Vacant)?;
        r.pairs[index] = Pair {
            state: State::Creating,
            device,
            device_cookie: cookie,
            heap,
            resource,
            claim,
            mappable: plan.mappable,
            kind: plan.kind,
            cpu_page: shape_snapshot.cpu_page,
            heap_class:shape_snapshot.heap_flags,
            references: 0,
            descriptor_references: 0,
            heap_bytes: plan.heap_bytes,
            resource_bytes: if heap_only{0}else{plan.resource_bytes},
            initial_state: unsafe { shape.read() }.initial_state,
            ..Pair::vacant()
        };
        Some(index)
    });
    let Some(index) = index else {
        release_claim(claim);
        return E_OUTOFMEMORY;
    };
    let mut buffer = BufferResult::default();
    let mut blob = opened.map_or(0,|open|open.blob);
    let texture_heap=heap_only && matches!(shape_snapshot.heap_flags,HEAP_RT_DS|HEAP_NON_RT_DS|HEAP_TEXTURES);
    let mut status = if let Some(open)=opened {unsafe{
        let import=if texture_heap{ql_dx12_native_heap_buffer_import}else{ql_dx12_native_buffer_import};
        import(claim.adapter,open.blob,&open.facts,
            plan.required_properties,plan.pool,&mut buffer)
    }}else{unsafe {
        let create=if texture_heap{ql_dx12_native_heap_buffer_create}else if heap_only&&plan.kind==resources::DEFAULT{ql_dx12_native_full_heap_buffer_create}else{ql_dx12_native_buffer_create};
        create(
            claim.adapter,
            plan.kind,
            plan.heap_bytes,
            plan.required_properties,
            plan.pool,
            &mut buffer,
            if wddm.is_some() {
                &mut blob
            } else {
                core::ptr::null_mut()
            },
        )
    }};
    // The backing token is already owned by the internal buffer registry. Keep
    // it in this hidden native record before any possible GPU initialization.
    with_registry(|r| r.pairs[index].token = buffer.token);
    if status >= 0 {
        let required = if plan.mappable {
            resources::HOST_VISIBLE | resources::HOST_COHERENT
                | if plan.required_properties == resources::HOST_CACHED { resources::HOST_CACHED } else { 0 }
        } else if plan.pool == MEMORY_L0 {
            // GPU-only system heaps still select actual non-local memory;
            // host-visible Vulkan backing does not grant public CPU mapping.
            resources::HOST_VISIBLE | resources::HOST_COHERENT
        } else {
            resources::DEVICE_LOCAL
        };
        if buffer.token == 0
            || buffer.version != resources::VERSION
            || buffer.size as usize != core::mem::size_of::<BufferResult>()
            || buffer.kind != plan.kind
            || buffer.byte_size != plan.heap_bytes
            || buffer.allocation_size < plan.heap_bytes
            || buffer.properties & required != required
            || (plan.required_properties == resources::REQUIRE_WRITE_COMBINED
                && buffer.properties & resources::HOST_CACHED != 0)
        {
            status = E_FAIL;
        } else if opened.is_none() && (plan.kind==resources::DEFAULT || wddm.is_some()) {
            let mut result = TransferResult::default();
            status = unsafe {
                if plan.kind==resources::DEFAULT {ql_dx12_native_buffer_initialize(claim.adapter,buffer.token,&mut result)}
                else {ql_dx12_native_buffer_release_for_sharing(claim.adapter,buffer.token,&mut result)}
            };
            let observed = initialization_observed(status, result);
            // Every attempted negative result remains drain-only, even if an
            // observed counter advanced: shared fault merging can retain pins.
            with_registry(|r| {
                r.pairs[index].initialization_pending = result.attempted != 0 && !observed;
            });
            if status >= 0 && !observed {
                status = E_FAIL;
            }
        }
    }
    if status >= 0 {
        if let Some((runtime, callbacks)) = wddm {
            let mut owner = 0;
            status = if let Some(open)=opened {unsafe{
                ql_dx12_wddm_open_native_buffer(&callbacks,runtime,runtime_resource,
                    open.kernel_resource,open.allocation,open.facts.allocation_size,
                    u32::from(plan.kind!=resources::UPLOAD),&mut owner)
            }}else if public {
                let mut facts = resources::BufferSharedAllocation::default();
                let status = unsafe { ql_dx12_native_buffer_shared_allocation(claim.adapter,buffer.token,&mut facts) };
                if status < 0 { status } else {
                    unsafe { ql_dx12_wddm_bind_native_buffer(&callbacks,runtime,runtime_resource,blob,
                        &shape_snapshot,&facts,u32::from(plan.kind != resources::UPLOAD),&mut owner) }
                }
            } else { unsafe {
                ql_dx12_wddm_bind_buffer(
                    &callbacks,
                    runtime,
                    blob,
                    buffer.allocation_size,
                    // VidMm owns the whole heap allocation. The resource view
                    // keeps its independent width in Pair/reflection metadata.
                    plan.heap_bytes,
                    u32::from(plan.kind != resources::UPLOAD),
                    &mut owner,
                )
            }};
            with_registry(|r| r.pairs[index].wddm_owner = owner);
        }
    }
    if status >= 0 {
        status = unsafe { ql_dx12_native_external_child_publish(claim.child) };
    }
    if status < 0 {
        if status == 0x887A_0005u32 as i32 {
            let _ = unsafe { ql_dx12_native_parent_fault(claim.adapter, status) };
        }
        let pair = with_registry(|r| {
            let p = &mut r.pairs[index];
            p.state = State::Rollback;
            p.token = buffer.token;
            p.original_error = status;
            p.operating = true;
            *p
        });
        // Failed helper output stays the zero local; registry-owned backing and
        // all native keys remain retained until attempted work is safely drained
        // and actual backing cleanup succeeds. Collection retries hidden owners.
        let _ = cleanup(index, pair);
        return status;
    }
    with_registry(|r| {
        r.pairs[index].token = buffer.token;
        r.pairs[index].state = State::Live;
    });
    unsafe {
        output.write(Created {
            heap_cookie: claim.heap_cookie,
            resource_cookie: claim.resource_cookie,
        });
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_resources_retire(
    device: usize,
    cookie: u64,
    heap: usize,
    heap_cookie: u64,
    resource: usize,
    resource_cookie: u64,
) -> i32 {
    let pair = with_registry(|r| {
        let index = r
            .pairs
            .iter()
            .position(|p| {
                matches!(p.state, State::Live | State::Retiring)
                    && p.device == device
                    && p.device_cookie == cookie
                    && p.heap == heap
                    && p.claim.heap_cookie == heap_cookie
                    && p.resource == resource
                    && p.claim.resource_cookie == resource_cookie
            })
            .ok_or(E_INVALIDARG)?;
        let p = &mut r.pairs[index];
        if p.resource != resource || p.claim.resource_cookie != resource_cookie {
            return Err(E_INVALIDARG);
        }
        if p.operating || p.maps != 0 || p.references != 0 || p.descriptor_references != 0 {
            return Err(BUSY);
        }
        p.state = State::Retiring;
        p.operating = true;
        Ok((index, *p))
    });
    let (index, pair) = match pair {
        Ok(p) => p,
        Err(s) => return s,
    };
    cleanup(index, pair)
}

/// pData is a caller-owned pointer output; output references a distinct C local.
/// Address-range validation precedes all mapping and rejects native cookie aliases.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_resources_map(
    device: usize,
    cookie: u64,
    heap: usize,
    heap_cookie: u64,
    caller_output: usize,
    output: *mut usize,
) -> i32 {
    unsafe {
        map(
            device,
            cookie,
            heap,
            heap_cookie,
            caller_output,
            output,
            false,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_resources_map_public(
    device: usize,
    cookie: u64,
    heap: usize,
    heap_cookie: u64,
    caller_output: usize,
    output: *mut usize,
) -> i32 {
    unsafe {
        map(
            device,
            cookie,
            heap,
            heap_cookie,
            caller_output,
            output,
            true,
        )
    }
}

unsafe fn map(
    device: usize,
    cookie: u64,
    heap: usize,
    heap_cookie: u64,
    caller_output: usize,
    output: *mut usize,
    public: bool,
) -> i32 {
    if output.is_null()
        || caller_output.checked_add(STORAGE_BYTES).is_none()
        || unsafe { ql_dx12_native_output_available(caller_output, STORAGE_BYTES) } == 0
    {
        return E_INVALIDARG;
    }
    let pair = with_registry(|r| {
        let index = owned(r, device, cookie, heap, heap_cookie).ok_or(E_INVALIDARG)?;
        let generation = r.pairs[index].claim.resource_cookie;
        let alias_references = r.pairs.iter().filter(|p| p.state != State::Vacant && p.parent == Some((index, generation))).count() as u32;
        let p = &mut r.pairs[index];
        if !p.mappable {
            return Err(E_INVALIDARG);
        }
        let upload_read = public && p.kind == resources::UPLOAD;
        let public_readback = public && p.kind == resources::READBACK;
        if p.offered
            || p.operating
            // Public nesting retains the same address; only counter overflow
            // bounds it. The frozen private surface keeps its original cap.
            || p.maps.checked_add(1).is_none()
            || (!public && p.maps >= MAX_MAP_REFERENCES)
            || (!upload_read
                && p.references != 0
                && !(public_readback && p.references == p.public_writer_references + alias_references))
            || (p.maps != 0 && p.public_readback_map != public_readback)
            || (p.maps != 0 && p.upload_read_map != upload_read)
        {
            return Err(BUSY);
        }
        p.operating = true;
        Ok((index, *p, upload_read, public_readback))
    });
    let (index, pair, upload_read, public_readback) = match pair {
        Ok(p) => p,
        Err(s) => return s,
    };
    let mut address = pair.address as *mut core::ffi::c_void;
    let mut status = unsafe { ql_dx12_native_parent_status(pair.claim.adapter) };
    if status >= 0 && pair.maps == 0 {
        status = unsafe {
            if upload_read {
                ql_dx12_native_buffer_map_upload(pair.claim.adapter, pair.token, &mut address)
            } else if public_readback {
                ql_dx12_native_buffer_map_readback_public(
                    pair.claim.adapter,
                    pair.token,
                    &mut address,
                )
            } else {
                ql_dx12_native_buffer_map(pair.claim.adapter, pair.token, &mut address)
            }
        };
    }
    if status >= 0 && address.is_null() {
        status = E_FAIL;
    }
    with_registry(|r| {
        let p = &mut r.pairs[index];
        p.operating = false;
        if status >= 0 {
            p.maps += 1;
            p.upload_read_map = upload_read;
            p.public_readback_map = public_readback;
            p.address = address as usize;
        }
    });
    if status >= 0 {
        unsafe { output.write(address as usize) };
    }
    status
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_resources_unmap(
    device: usize,
    cookie: u64,
    heap: usize,
    heap_cookie: u64,
) -> i32 {
    let pair = with_registry(|r| {
        let index = owned(r, device, cookie, heap, heap_cookie).ok_or(E_INVALIDARG)?;
        let p = &mut r.pairs[index];
        if p.operating {
            return Err(BUSY);
        }
        if p.maps == 0 {
            return Err(E_INVALIDARG);
        }
        p.operating = true;
        Ok((index, *p))
    });
    let (index, pair) = match pair {
        Ok(p) => p,
        Err(s) => return s,
    };
    let status = if pair.maps > 1 {
        0
    } else {
        unsafe { ql_dx12_native_buffer_unmap(pair.claim.adapter, pair.token) }
    };
    with_registry(|r| {
        let p = &mut r.pairs[index];
        p.operating = false;
        if status >= 0 {
            p.maps -= 1;
            if p.maps == 0 {
                p.upload_read_map = false;
                p.public_readback_map = false;
                p.address = 0;
            }
        }
    });
    status
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_resources_valid_public_shape(shape: *const Shape) -> u8 {
    u8::from(!shape.is_null() && public_plan(&unsafe { shape.read() }).is_some())
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_resources_valid_shape(shape: *const Shape) -> u8 {
    u8::from(!shape.is_null() && plan(&unsafe { shape.read() }).is_some())
}

/// Inspect retained resource bounds without widening them to the backing heap.
/// Exact-size output belongs to a validated disjoint local C snapshot.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_resources_extent(
    device: usize,
    cookie: u64,
    resource: usize,
    resource_cookie: u64,
    output: *mut Extent,
) -> i32 {
    if output.is_null() {
        return E_INVALIDARG;
    }
    let extent = with_registry(|r| {
        r.pairs
            .iter()
            .find(|p| {
                p.state == State::Live
                    && p.device == device
                    && p.device_cookie == cookie
                    && p.resource == resource
                    && p.claim.resource_cookie == resource_cookie
            })
            .map(|p| Extent {
                heap_bytes: p.heap_bytes,
                resource_bytes: p.resource_bytes,
            })
    });
    match extent {
        Some(extent) => {
            unsafe { output.write(extent) };
            0
        }
        None => E_INVALIDARG,
    }
}

unsafe extern "C" {
    fn ql_dx12_wddm_map_reserved(owner:usize,allocation:u32,offset:u64,allocation_bytes:u64,accepted:*mut u32)->i32;
    fn ql_dx12_wddm_poll_reserved(owner:usize)->i32;
}

/// An image placement pins the actual reusable heap independently of its
/// resource. The native image registry releases this after OS unmapping.
#[derive(Clone,Copy)]
pub struct ImageHeapLease {index:usize,cookie:u64,pub token:u64,pub bytes:u64,pub allocation:u32}
pub fn retain_image_heap(device:usize,cookie:u64,heap:usize,heap_cookie:u64,
    flags:u32,offset:u64,bytes:u64)->Result<ImageHeapLease,i32>{
    native_objects::with_device_admission(device,cookie,||{
        let r=unsafe{&mut *REGISTRY.0.get()};
        let index=owned(r,device,cookie,heap,heap_cookie).ok_or(E_INVALIDARG)?;
        let p=&mut r.pairs[index];
        let class=if flags&3!=0{HEAP_RT_DS}else{HEAP_NON_RT_DS};
        if p.resource!=0 || p.kind!=resources::DEFAULT || (p.heap_class!=class && p.heap_class!=HEAP_TEXTURES) || p.token==0 ||
            offset%HEAP_ALIGNMENT!=0 || bytes==0 || offset.checked_add(bytes).is_none_or(|end|end>p.heap_bytes){return Err(E_INVALIDARG);}
        if p.operating || p.offered || p.references==u32::MAX{return Err(BUSY);}
        let allocation=unsafe{ql_dx12_wddm_image_allocation(p.wddm_owner)};
        if allocation==0{return Err(E_INVALIDARG);}
        p.references+=1;
        Ok(ImageHeapLease{index,cookie:heap_cookie,token:p.token,bytes:p.heap_bytes,allocation})
    })
}
/// Clone the exact retained physical owner while the caller holds the common
/// policy lock. No callback,allocation or nested lock occurs here.
pub(crate) unsafe fn clone_image_heap_locked(lease:ImageHeapLease)->Result<ImageHeapLease,i32>{
    let r=unsafe{&mut *REGISTRY.0.get()};let p=&mut r.pairs[lease.index];
    if p.state!=State::Live || p.claim.heap_cookie!=lease.cookie || p.token!=lease.token{return Err(E_INVALIDARG);}
    if p.operating || p.offered{return Err(BUSY);}
    p.references=p.references.checked_add(1).ok_or(E_OUTOFMEMORY)?;
    Ok(lease)
}
/// The caller holds the policy lock and a retained exact heap generation.
#[allow(dead_code)]
pub(crate) unsafe fn image_heap_available_locked(lease:ImageHeapLease)->Result<(),i32>{
    let p=unsafe{(*REGISTRY.0.get()).pairs[lease.index]};
    assert!(p.state==State::Live && p.claim.heap_cookie==lease.cookie && p.references!=0);
    if p.operating || p.offered{Err(BUSY)}else{Ok(())}
}
pub fn release_image_heap(lease:ImageHeapLease){
    with_registry(|r|{let p=&mut r.pairs[lease.index];
        assert!(p.state==State::Live && p.claim.heap_cookie==lease.cookie && p.references!=0);
        p.references-=1;
    });
}

/// Queue-owned whole-buffer placement. Accepted paging transfers the heap pin
/// to the resource even if completion or subsequent cancellation is uncertain.
pub struct PlacementLease {
    id:u64,resource:usize,heap:usize,resource_cookie:u64,heap_cookie:u64,
    offset:u64,started:bool,heap_pin:bool,zero:bool,
    source:Option<(usize,u64,u64)>,
    sparse:Option<sparse_buffers::Lease>,
}
pub fn retain_placement(device:usize,cookie:u64,resource:usize,resource_cookie:u64,
    heap:usize,heap_cookie:u64,offset:u64,tiles:u32)->Result<PlacementLease,i32> {
    if sparse_buffers::active(device,cookie,resource,resource_cookie){return sparse_buffers::retain_whole(device,cookie,resource,resource_cookie,heap,heap_cookie,offset,tiles);}
    match native_objects::wddm_resource_callbacks(device,cookie)? {
        Some((_,callbacks)) if callbacks.create_paging!=0 && callbacks.destroy_paging!=0 && callbacks.map_gpuva!=0=>(),
        _=>return Err(0x8000_4002u32 as i32),
    }
    native_objects::with_device_admission(device,cookie,||{
        let r=unsafe{&mut *REGISTRY.0.get()};
        let resource=r.pairs.iter().position(|p|p.state==State::Live && p.device==device && p.device_cookie==cookie &&
            p.resource==resource && p.claim.resource_cookie==resource_cookie).ok_or(E_INVALIDARG)?;
        let heap=owned(r,device,cookie,heap,heap_cookie).ok_or(E_INVALIDARG)?;
        let p=r.pairs[resource];let h=r.pairs[heap];
        if !p.reserved || p.parent.is_some() || h.resource!=0 || h.kind!=resources::DEFAULT ||
            h.heap_class!=HEAP_BUFFERS || h.token==0 || h.wddm_owner==0 ||
            (tiles!=0 && u64::from(tiles)*HEAP_ALIGNMENT!=p.heap_bytes) || offset%HEAP_ALIGNMENT!=0 ||
            offset.checked_add(p.heap_bytes).is_none_or(|end|end>h.heap_bytes){return Err(E_INVALIDARG);}
        if (p.operating && p.mapping_references==0) || h.operating || h.offered || p.references==u32::MAX || h.references==u32::MAX ||
            p.mapping_references==u32::MAX {return Err(BUSY);}
        let id=r.next_mapping;r.next_mapping=id.checked_add(1).ok_or(E_OUTOFMEMORY)?;
        r.pairs[resource].references+=1;r.pairs[resource].mapping_references+=1;r.pairs[heap].references+=1;
        Ok(PlacementLease{id,resource,heap,resource_cookie,heap_cookie,offset,started:false,heap_pin:true,zero:false,source:None,sparse:None})
    })
}
/// A NULL tile range updates the real reserved VA to the OS zero state.
pub fn retain_zero_placement(device:usize,cookie:u64,resource:usize,generation:u64,tiles:u32)->Result<PlacementLease,i32>{
    if sparse_buffers::active(device,cookie,resource,generation){return sparse_buffers::retain_whole(device,cookie,resource,generation,0,0,0,tiles);}
    native_objects::with_device_admission(device,cookie,||{
        let r=unsafe{&mut *REGISTRY.0.get()};let index=r.pairs.iter().position(|p|p.state==State::Live &&
            p.device==device && p.device_cookie==cookie && p.resource==resource && p.claim.resource_cookie==generation).ok_or(E_INVALIDARG)?;
        let p=r.pairs[index];
        if !p.reserved || p.parent.is_some() || (tiles!=0 && u64::from(tiles)*HEAP_ALIGNMENT!=p.heap_bytes){return Err(E_INVALIDARG);}
        if (p.operating && p.mapping_references==0) || p.offered || p.references==u32::MAX || p.mapping_references==u32::MAX{return Err(BUSY);}
        let id=r.next_mapping;r.next_mapping=id.checked_add(1).ok_or(E_OUTOFMEMORY)?;
        r.pairs[index].references+=1;r.pairs[index].mapping_references+=1;
        Ok(PlacementLease{id,resource:index,heap:usize::MAX,resource_cookie:generation,heap_cookie:0,offset:0,started:false,heap_pin:false,zero:true,source:None,sparse:None})
    })
}
/// Copy the source mapping at its ordered service point, not at API entry.
/// A source may still await a preceding placement; its logical owner survives
/// until the destination has acquired its own physical heap reference.
pub fn retain_mapping_copy(device:usize,cookie:u64,destination:usize,destination_cookie:u64,
    source:usize,source_cookie:u64,source_offset:u64,tiles:u32)->Result<PlacementLease,i32>{
    if sparse_buffers::active(device,cookie,destination,destination_cookie)||sparse_buffers::active(device,cookie,source,source_cookie){
        if source_offset%HEAP_ALIGNMENT!=0||source_offset/HEAP_ALIGNMENT>u64::from(u32::MAX){return Err(E_INVALIDARG);}
        return sparse_buffers::retain_copy(device,cookie,destination,destination_cookie,0,source,source_cookie,(source_offset/HEAP_ALIGNMENT)as u32,tiles);
    }
    native_objects::with_device_admission(device,cookie,||{
        let r=unsafe{&mut *REGISTRY.0.get()};
        let find=|resource,generation|r.pairs.iter().position(|p|p.state==State::Live && p.device==device &&
            p.device_cookie==cookie && p.resource==resource && p.claim.resource_cookie==generation);
        let resource=find(destination,destination_cookie).ok_or(E_INVALIDARG)?;
        let source=find(source,source_cookie).ok_or(E_INVALIDARG)?;
        let d=r.pairs[resource];let s=r.pairs[source];
        if !d.reserved || !s.reserved || tiles==0 || source_offset%HEAP_ALIGNMENT!=0 ||
            u64::from(tiles)*HEAP_ALIGNMENT!=d.heap_bytes ||
            source_offset.checked_add(d.heap_bytes).is_none_or(|end|end>s.heap_bytes){return Err(E_INVALIDARG);}
        for index in [resource,source]{let p=r.pairs[index];if (p.operating && p.mapping_references==0) || p.references==u32::MAX || p.mapping_references==u32::MAX{return Err(BUSY);}}
        let id=r.next_mapping;r.next_mapping=id.checked_add(1).ok_or(E_OUTOFMEMORY)?;
        r.pairs[resource].references+=1;r.pairs[resource].mapping_references+=1;
        if source!=resource{r.pairs[source].references+=1;r.pairs[source].mapping_references+=1;}
        Ok(PlacementLease{id,resource,resource_cookie:destination_cookie,heap:usize::MAX,heap_cookie:0,
            offset:0,started:false,heap_pin:false,zero:false,source:Some((source,source_cookie,source_offset)),sparse:None})
    })
}

/// The queue worker holds the adapter mapping gate across pending OS paging.
pub fn service_placement(lease:&mut PlacementLease)->i32 {
    if let Some(sparse)=lease.sparse.as_mut(){return sparse_buffers::service(sparse);}
    let owned=with_registry(|r|{
        let p=r.pairs[lease.resource];
        assert!(p.state==State::Live && p.claim.resource_cookie==lease.resource_cookie);
        if let Some((index,generation,source_offset))=lease.source {
            let source=r.pairs[index];
            assert!(source.state==State::Live && source.claim.resource_cookie==generation);
            if source.operating || (source.pending_mapping!=0 && source.pending_mapping!=lease.id){return Err(BUSY);}
            // A whole-resource self-copy changes no mapping, including NULL.
            if index==lease.resource{return Ok(None);}
            if lease.heap==usize::MAX && !lease.zero {
                if source.placement_parent.is_none() && source.token==0{lease.zero=true;}
                else {
                let Some((heap,generation))=source.placement_parent else{return Err(0x8000_4002u32 as i32);};
                let h=r.pairs[heap];
                assert!(h.state==State::Live && h.claim.heap_cookie==generation);
                if h.operating || h.offered || h.references==u32::MAX{return Err(BUSY);}
                let offset=source.base_offset.checked_add(source_offset).ok_or(E_INVALIDARG)?;
                if offset.checked_add(p.heap_bytes).is_none_or(|end|end>h.heap_bytes){return Err(E_INVALIDARG);}
                r.pairs[heap].references+=1;
                lease.heap=heap;lease.heap_cookie=generation;lease.offset=offset;lease.heap_pin=true;
                }
            }
        }
        let h=if lease.zero{None}else{Some(r.pairs[lease.heap])};
        if let Some(h)=h{assert!(h.state==State::Live && h.claim.heap_cookie==lease.heap_cookie);}
        let alias_pins=r.pairs.iter().filter(|child|child.state!=State::Vacant &&
            child.parent==Some((lease.resource,p.claim.resource_cookie))).count() as u32;
        if p.operating || h.is_some_and(|h|h.operating || h.offered) ||
            p.pending_mapping!=0 && p.pending_mapping!=lease.id ||
            p.references!=p.copy_references+p.mapping_references+p.recording_references+alias_pins {return Err(BUSY);}
        r.pairs[lease.resource].operating=true;
        if h.is_some(){r.pairs[lease.heap].operating=true;}
        Ok(Some((p,h)))
    });
    let (resource,heap)=match owned{Ok(Some(v))=>v,Ok(None)=>return 0,Err(e)=>return e};
    let mut accepted=0;
    let status=if lease.started {unsafe{ql_dx12_wddm_poll_reserved(resource.wddm_owner)}} else {
        let (allocation,offset,bytes)=if let Some(heap)=heap{(unsafe{ql_dx12_wddm_image_allocation(heap.wddm_owner)},lease.offset,heap.heap_bytes)}else{(0,0,0)};
        unsafe{ql_dx12_wddm_map_reserved(resource.wddm_owner,allocation,offset,bytes,&mut accepted)}
    };
    with_registry(|r|{
        r.pairs[lease.resource].operating=false;if heap.is_some(){r.pairs[lease.heap].operating=false;}
        if accepted!=0 {
            assert!((lease.zero || lease.heap_pin) && !lease.started && r.pairs[lease.resource].pending_parent.is_none());
            r.pairs[lease.resource].pending_parent=if lease.zero{None}else{Some((lease.heap,lease.heap_cookie))};
            r.pairs[lease.resource].pending_mapping=lease.id;
            lease.heap_pin=false;lease.started=true;
        }
        if status>=0 {
            let old=r.pairs[lease.resource].placement_parent;
            if let Some((index,generation))=old {
                assert!(r.pairs[index].claim.heap_cookie==generation && r.pairs[index].references!=0);
                r.pairs[index].references-=1;
            }
            let p=&mut r.pairs[lease.resource];
            p.placement_parent=p.pending_parent.take();p.pending_mapping=0;
            p.token=heap.map_or(0,|heap|heap.token);p.kind=resources::DEFAULT;p.base_offset=if lease.zero{0}else{lease.offset};
        }
    });
    status
}
/// Readonly physical identity of an existing queued mapping owner. The shared
/// policy lock is held and the scheduler has excluded a mutable service ticket.
#[allow(dead_code)]
pub(crate) unsafe fn placement_names_allocation_locked(lease:&PlacementLease,allocation:u32)->bool{
    if let Some(sparse)=lease.sparse.as_ref(){return unsafe{sparse_buffers::names_locked(sparse,allocation)};}
    if allocation==0{return false;}
    let r=unsafe{&*REGISTRY.0.get()};
    let names=|index:usize,generation:u64|{
        let p=r.pairs[index];assert!(p.state==State::Live && p.claim.heap_cookie==generation && p.references!=0);
        (unsafe{ql_dx12_wddm_image_allocation(p.wddm_owner)})==allocation
    };
    if lease.started{let p=r.pairs[lease.resource];for parent in [p.placement_parent,p.pending_parent].into_iter().flatten(){if names(parent.0,parent.1){return true;}}}
    if lease.zero{return false;}
    if lease.heap!=usize::MAX && names(lease.heap,lease.heap_cookie){return true;}
    if let Some((index,generation,_))=lease.source{
        let mut p=r.pairs[index];assert!(p.state==State::Live && p.claim.resource_cookie==generation && p.references!=0);
        while let Some((index,generation))=p.parent{
            p=r.pairs[index];assert!(p.state==State::Live && p.claim.resource_cookie==generation && p.references!=0);
        }
        if let Some((index,generation))=p.placement_parent{return names(index,generation);}
    }
    false
}
pub fn placement_pending(lease:&PlacementLease)->bool{lease.started||lease.sparse.as_ref().is_some_and(sparse_buffers::pending)}
pub fn release_placement(mut lease:PlacementLease){
    if let Some(sparse)=lease.sparse.take(){sparse_buffers::release(sparse);return;}
    with_registry(|r|{
        let p=&mut r.pairs[lease.resource];
        assert!(p.state==State::Live && p.claim.resource_cookie==lease.resource_cookie && p.mapping_references!=0);
        p.references-=1;p.mapping_references-=1;
        if let Some((index,generation,_))=lease.source && index!=lease.resource{
            let source=&mut r.pairs[index];
            assert!(source.state==State::Live && source.claim.resource_cookie==generation && source.mapping_references!=0);
            source.references-=1;source.mapping_references-=1;
        }
        if lease.heap_pin {let h=&mut r.pairs[lease.heap];assert!(h.state==State::Live && h.claim.heap_cookie==lease.heap_cookie && h.references!=0);h.references-=1;}
    });
}

/// A recorded native copy owns these resource references until list retirement.
/// An attempted queue submission moves this unique lease with its exact recording
/// owners. Observed completion or an actual safe drain is required before release.
pub struct CopyLease {
    public_readback_write: bool,
    unified: bool,
    source_logical_offset:u64,
    destination_logical_offset:u64,
    source_cookie:u64,
    destination_cookie:u64,
    source: usize,
    destination: usize,
    pub adapter: usize,
    pub source_token: u64,
    pub destination_token: u64,
    pub source_offset: u64,
    pub destination_offset: u64,
    pub bytes: u64,
}

impl CopyLease{
    #[allow(dead_code)]
    pub(crate) unsafe fn names_allocation_locked(&self,allocation:u32)->bool{
        unsafe{retained_names_span_locked(self.source,self.source_cookie,self.source_logical_offset,self.bytes,allocation) || retained_names_span_locked(self.destination,self.destination_cookie,self.destination_logical_offset,self.bytes,allocation)}
    }
}

pub fn retain_copy(
    device: usize,
    device_cookie: u64,
    source: usize,
    source_cookie: u64,
    destination: usize,
    destination_cookie: u64,
    source_offset: u64,
    destination_offset: u64,
    bytes: u64,
    unified: bool,
    whole_resource: bool,
    source_state: Option<u32>,
    destination_state: Option<u32>,
) -> Result<CopyLease, i32> {
    if source == destination
        || (whole_resource
            && (!unified || source_offset != 0 || destination_offset != 0 || bytes != 0))
        || (!whole_resource && bytes == 0)
        || (!unified
            && (source_offset % crate::transfer::COPY_ALIGNMENT != 0
                || destination_offset % crate::transfer::COPY_ALIGNMENT != 0
                || bytes % crate::transfer::COPY_ALIGNMENT != 0))
    {
        return Err(E_INVALIDARG);
    }
    with_registry(|registry| {
        let find = |storage, cookie| {
            registry.pairs.iter().position(|pair| {
                pair.state == State::Live
                    && pair.device == device
                    && pair.device_cookie == device_cookie
                    && pair.resource == storage
                    && pair.claim.resource_cookie == cookie
            })
        };
        let source = find(source, source_cookie).ok_or(E_INVALIDARG)?;
        let destination = find(destination, destination_cookie).ok_or(E_INVALIDARG)?;
        let src = registry.pairs[source];
        let dst = registry.pairs[destination];
        if !unified && (src.parent.is_some()||dst.parent.is_some()){return Err(E_INVALIDARG);}
        // Whole-resource copies derive logical Width while pinning both exact
        // generations, never from rounded heap/allocation sizes or caller data.
        let bytes = if whole_resource {
            if src.resource_bytes != dst.resource_bytes {
                return Err(E_INVALIDARG);
            }
            src.resource_bytes
        } else {
            bytes
        };
        let source_kind=if unified && src.reserved {resources::DEFAULT}else{src.kind};
        let destination_kind=if unified && dst.reserved {resources::DEFAULT}else{dst.kind};
        if (!unified && (src.kind != resources::UPLOAD || dst.kind != resources::READBACK))
            || !matches!(source_kind, resources::UPLOAD | resources::DEFAULT)
            || !matches!(destination_kind, resources::DEFAULT | resources::READBACK)
            || (if unified {
                !buffer_state_allows(
                    source_kind,
                    source_state.unwrap_or(buffer_execution_state(&src)),
                    COPY_SOURCE,
                )
            } else {
                source_state.unwrap_or(src.initial_state) != COPY_SOURCE
            })
            || (if unified {
                !buffer_state_allows(
                    destination_kind,
                    destination_state.unwrap_or(buffer_execution_state(&dst)),
                    COPY_DEST,
                )
            } else {
                destination_state.unwrap_or(dst.initial_state) != COPY_DEST
            })
            || source_offset
                .checked_add(bytes)
                .is_none_or(|end| end > src.resource_bytes)
            || destination_offset
                .checked_add(bytes)
                .is_none_or(|end| end > dst.resource_bytes)
        {
            return Err(E_INVALIDARG);
        }
        if src.offered
            || dst.offered
            || src.operating
            || dst.operating
            || (src.maps != 0 && !(unified && src.upload_read_map && src.kind == resources::UPLOAD))
            || (dst.maps != 0
                && !(unified && dst.public_readback_map && dst.kind == resources::READBACK))
            || src.references == u32::MAX
            || dst.references == u32::MAX
            || dst.exclusive_readback_write
        {
            return Err(BUSY);
        }
        registry.pairs[source].references += 1;
        registry.pairs[destination].references += 1;
        if unified {
            registry.pairs[source].copy_references+=1;
            registry.pairs[destination].copy_references+=1;
        }
        let public_readback_write = unified && dst.kind == resources::READBACK;
        if public_readback_write {
            registry.pairs[destination].public_writer_references = registry.pairs[destination]
                .public_writer_references
                .checked_add(1)
                .expect("public writer count is a subset of resource references");
        }
        Ok(CopyLease {
            public_readback_write,
            unified,source_logical_offset:source_offset,destination_logical_offset:destination_offset,
            source_cookie:src.claim.resource_cookie,destination_cookie:dst.claim.resource_cookie,
            source,
            destination,
            adapter: src.claim.adapter,
            source_token: src.token,
            destination_token: dst.token,
            source_offset: src.base_offset+source_offset,
            destination_offset: dst.base_offset+destination_offset,
            bytes,
        })
    })
}

pub struct CopyBinding {
    pub source_token:u64,pub destination_token:u64,
    pub source_offset:u64,pub destination_offset:u64,pub bytes:u64,
}
fn resolve_copy_pair(copy:&CopyLease,src:&Pair,dst:&Pair)->Result<CopyBinding,i32>{
    if src.state!=State::Live || dst.state!=State::Live || src.claim.adapter!=copy.adapter || dst.claim.adapter!=copy.adapter ||
        src.claim.resource_cookie!=copy.source_cookie || dst.claim.resource_cookie!=copy.destination_cookie ||
        src.references==0 || dst.references==0 || !matches!(src.kind,resources::UPLOAD|resources::DEFAULT) ||
        !matches!(dst.kind,resources::DEFAULT|resources::READBACK) || src.token==0 || dst.token==0 ||
        copy.source_logical_offset.checked_add(copy.bytes).is_none_or(|end|end>src.resource_bytes) ||
        copy.destination_logical_offset.checked_add(copy.bytes).is_none_or(|end|end>dst.resource_bytes){return Err(E_INVALIDARG);}
    if src.operating || dst.operating || src.offered || dst.offered{return Err(BUSY);}
    let source_offset=src.base_offset.checked_add(copy.source_logical_offset).ok_or(E_INVALIDARG)?;
    let destination_offset=dst.base_offset.checked_add(copy.destination_logical_offset).ok_or(E_INVALIDARG)?;
    unsafe{sparse_buffers::available_locked(src,source_offset,copy.bytes)?;sparse_buffers::available_locked(dst,destination_offset,copy.bytes)?;}
    if src.token==dst.token && source_offset<destination_offset.checked_add(copy.bytes).ok_or(E_INVALIDARG)? &&
        destination_offset<source_offset.checked_add(copy.bytes).ok_or(E_INVALIDARG)?{return Err(E_INVALIDARG);}
    Ok(CopyBinding{source_token:src.token,destination_token:dst.token,source_offset,destination_offset,bytes:copy.bytes})
}
/// Recorded public copies retain logical identities; resolve their current
/// physical ranges only while the queue owns the pending recording exclusively.
pub fn resolve_copy(copy:&CopyLease)->Result<CopyBinding,i32>{
    with_registry(|r|resolve_copy_pair(copy,&current_pair(r,copy.source)?,&current_pair(r,copy.destination)?))
}
/// The caller holds the shared policy lock and the exact copy generation.
#[allow(dead_code)]
pub(crate) unsafe fn resolve_copy_locked(copy:&CopyLease)->Result<CopyBinding,i32>{
    let r=unsafe{&*REGISTRY.0.get()};
    resolve_copy_pair(copy,&current_pair(r,copy.source)?,&current_pair(r,copy.destination)?)
}

pub unsafe fn accept_copy_use_locked(copy:&CopyLease){
    let r=unsafe{&mut *REGISTRY.0.get()};
    for (index,generation) in [(copy.source,copy.source_cookie),(copy.destination,copy.destination_cookie)]{
        let p=&mut r.pairs[index];
        assert!(p.state==State::Live && p.claim.resource_cookie==generation && p.references!=0);
        if p.kind==resources::DEFAULT{p.submitted=true;}
    }
}

pub fn release_copy(lease: CopyLease) {
    with_registry(|registry| {
        assert!(
            registry.pairs[lease.source].state == State::Live
                && registry.pairs[lease.source].references != 0,
            "copy pins source resource"
        );
        assert!(
            registry.pairs[lease.destination].state == State::Live
                && registry.pairs[lease.destination].references != 0
                && !registry.pairs[lease.destination].exclusive_readback_write,
            "copy pins destination resource"
        );
        registry.pairs[lease.source].references -= 1;
        registry.pairs[lease.destination].references -= 1;
        if lease.unified {
            registry.pairs[lease.source].copy_references-=1;
            registry.pairs[lease.destination].copy_references-=1;
        }
        if lease.public_readback_write {
            assert!(
                registry.pairs[lease.destination].public_writer_references != 0,
                "exact public copy writer reference"
            );
            registry.pairs[lease.destination].public_writer_references -= 1;
        }
    });
}

/// Exclusive exact same-device READBACK write reference. Any existing native
/// resource reference conflicts with this lease; its private write-ownership
/// flag also prevents a later ordinary CopyLease from sharing the destination.
/// Only this exact cookie/token lease clears the flag. Retirement and private
/// Map reject while this owner is held. Genuine public writers separately join
/// the explicit persistent READBACK mapping class without relaxing exclusive
/// GPU-write admission. No allocation padding or fabricated pointer is exposed.
pub struct ReadbackLease {
    public_write: bool,
    index: usize,
    resource_cookie: u64,
    adapter: usize,
    token: u64,
}
impl ReadbackLease {
    #[allow(dead_code)]
    pub(crate) unsafe fn names_allocation_locked(&self,allocation:u32)->bool{
        unsafe{retained_names_allocation_locked(self.index,self.resource_cookie,allocation)}
    }

    pub fn adapter(&self) -> usize {
        self.adapter
    }
    pub fn token(&self) -> u64 {
        self.token
    }
}
pub fn retain_readback(
    device: usize,
    device_cookie: u64,
    resource: usize,
    resource_cookie: u64,
    offset: u64,
    bytes: u64,
    public_write: bool,
) -> Result<ReadbackLease, i32> {
    crate::native_objects::with_device_admission(device, device_cookie, || {
        // Device admission owns the common policy lock; no nested locking or
        // native callbacks occur during this registry validation/commit.
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let index = registry
            .pairs
            .iter()
            .position(|pair| {
                pair.state == State::Live
                    && pair.device == device
                    && pair.device_cookie == device_cookie
                    && pair.resource == resource
                    && pair.claim.resource_cookie == resource_cookie
            })
            .ok_or(E_INVALIDARG)?;
        let pair = &mut registry.pairs[index];
        if pair.kind != resources::READBACK
            || (!public_write && pair.parent.is_some())
            || bytes == 0
            || offset
                .checked_add(bytes)
                .is_none_or(|end| end > pair.resource_bytes)
        {
            return Err(E_INVALIDARG);
        }
        if pair.offered
            || pair.operating
            || (pair.maps != 0 && !(public_write && pair.public_readback_map))
            || pair.references != 0
            || pair.exclusive_readback_write
        {
            return Err(BUSY);
        }
        pair.references += 1;
        if public_write {
            pair.public_writer_references = pair
                .public_writer_references
                .checked_add(1)
                .expect("public image writer is a subset of resource references");
        }
        pair.exclusive_readback_write = true;
        Ok(ReadbackLease {
            public_write,
            index,
            resource_cookie,
            adapter: pair.claim.adapter,
            token: pair.token,
        })
    })
}
pub fn release_readback(lease: ReadbackLease) {
    with_registry(|registry| {
        let pair = &mut registry.pairs[lease.index];
        assert!(
            pair.state == State::Live
                && pair.claim.resource_cookie == lease.resource_cookie
                && pair.token == lease.token
                && pair.claim.adapter == lease.adapter
                && pair.references == 1
                && pair.exclusive_readback_write,
            "readback owns exact live resource reference"
        );
        pair.exclusive_readback_write = false;
        pair.references -= 1;
        if lease.public_write {
            assert!(
                pair.public_writer_references == 1,
                "exact exclusive public image writer"
            );
            pair.public_writer_references -= 1;
        } else {
            assert!(
                pair.public_writer_references == 0,
                "private image writers never enter public map eligibility"
            );
        }
    });
}

/// Exact same-device UPLOAD or public DEFAULT texture read reference. Read-only command owners may share
/// this source. Genuine UPLOAD mappings may coexist with GPU readers; frozen
/// private maps and retirement still honor independent exact owner pins.
pub struct UploadLease {
    index: usize,
    kind: u32,
    resource_cookie: u64,
    adapter: usize,
    token: u64,
    pub offset: u64,
    logical_offset:u64,bytes:u64,deferred:bool,
}
impl UploadLease {
    #[allow(dead_code)]
    pub(crate) unsafe fn names_allocation_locked(&self,allocation:u32)->bool{
        unsafe{retained_names_span_locked(self.index,self.resource_cookie,self.logical_offset,self.bytes,allocation)}
    }

    pub fn adapter(&self) -> usize {
        self.adapter
    }
    pub fn token(&self) -> u64 {
        self.token
    }
}
pub fn retain_upload(
    device: usize,
    device_cookie: u64,
    resource: usize,
    resource_cookie: u64,
    offset: u64,
    bytes: u64,
) -> Result<UploadLease, i32> {
    retain_texture_read(device,device_cookie,resource,resource_cookie,offset,bytes,None,false)
}
/// Public texture copies also read DEFAULT buffers. The exact logical interval
/// and generation are retained independently of GPU virtual address mapping.
pub fn retain_texture_source(device:usize,device_cookie:u64,resource:usize,resource_cookie:u64,offset:u64,bytes:u64,state:Option<u32>)->Result<UploadLease,i32>{
    retain_texture_read(device,device_cookie,resource,resource_cookie,offset,bytes,state,true)
}
fn retain_texture_read(device:usize,device_cookie:u64,resource:usize,resource_cookie:u64,offset:u64,bytes:u64,state:Option<u32>,public:bool)->Result<UploadLease,i32>{
    crate::native_objects::with_device_admission(device, device_cookie, || {
        // Admission already owns the common lock; only exact registry state is
        // read or committed here. No backend calls or nested locks occur.
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let index = registry
            .pairs
            .iter()
            .position(|pair| {
                pair.state == State::Live
                    && pair.device == device
                    && pair.device_cookie == device_cookie
                    && pair.resource == resource
                    && pair.claim.resource_cookie == resource_cookie
            })
            .ok_or(E_INVALIDARG)?;
        let pair = &mut registry.pairs[index];
        if !public && pair.parent.is_some(){return Err(E_INVALIDARG);}

        if !(pair.kind==resources::UPLOAD || (public && pair.kind==resources::DEFAULT))
            || (public && !buffer_state_allows(pair.kind,state.unwrap_or(buffer_execution_state(pair)),COPY_SOURCE))
            || bytes == 0
            || offset
                .checked_add(bytes)
                .is_none_or(|end| end > pair.resource_bytes)
        {
            return Err(E_INVALIDARG);
        }
        if pair.offered
            || pair.operating
            || (pair.maps != 0 && !pair.upload_read_map)
            || pair.references == u32::MAX
        {
            return Err(BUSY);
        }
        assert!(
            !pair.exclusive_readback_write,
            "UPLOAD cannot own a READBACK write lease"
        );
        pair.references += 1;
        if deferred_backing(pair){pair.recording_references+=1;}
        Ok(UploadLease {
            index,
            kind: pair.kind,
            resource_cookie,
            adapter: pair.claim.adapter,
            token: pair.token,
            offset: pair.base_offset+offset,logical_offset:offset,bytes,deferred:deferred_backing(pair),
        })
    })
}
pub fn release_upload(lease: UploadLease) {
    with_registry(|registry| {
        let pair = &mut registry.pairs[lease.index];
        assert!(
            pair.state == State::Live
                && pair.kind == lease.kind
                && pair.claim.resource_cookie == lease.resource_cookie
                && (lease.deferred || pair.token == lease.token)
                && pair.claim.adapter == lease.adapter
                && pair.references != 0
                && !pair.exclusive_readback_write,
            "texture transfer owns the exact live source generation"
        );
        pair.references -= 1;
        if lease.deferred{assert!(deferred_backing(pair) && pair.recording_references!=0);pair.recording_references-=1;}
    });
}

unsafe extern "C" {
    fn ql_dx12_native_buffer_requirements(
        adapter: usize,
        bytes: u64,
        shared: u8,
        output: *mut AllocationRequirements,
    ) -> i32;
}

/// Query the exact committed copy-buffer representation without allocating a
/// heap, publishing a resource key, mapping memory or submitting GPU work.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_resources_requirements(
    device: usize,
    cookie: u64,
    shape: *const Shape,
    alignment: u64,
    visible_node: u32,
    output: *mut AllocationRequirements,
) -> i32 {
    if shape.is_null()
        || output.is_null()
        || !matches!(alignment, 0 | HEAP_ALIGNMENT)
        || visible_node > 1
    {
        return E_INVALIDARG;
    }
    let mut shape = unsafe { shape.read() };
    if !matches!(shape.layout, 0 | ROW_MAJOR) {
        return E_INVALIDARG;
    }
    let Some(bytes) = shape
        .width
        .checked_add(HEAP_ALIGNMENT - 1)
        .map(|bytes| bytes & !(HEAP_ALIGNMENT - 1))
    else {
        return E_INVALIDARG;
    };
    // Allocation-info has no heap descriptor. Normalize only the fixed heap
    // geometry used by this resource subset; no real heap or memory is invented.
    shape.heap_bytes = bytes;
    shape.alignment = HEAP_ALIGNMENT;
    shape.memory_pool = MEMORY_L1;
    shape.cpu_page = CPU_NOT_AVAILABLE;
    shape.heap_flags = HEAP_BUFFERS;
    shape.creation_node = 0;
    shape.visible_node = visible_node;
    shape.layout = ROW_MAJOR;
    if public_plan(&shape).is_none() {
        return E_INVALIDARG;
    }
    let shared = match native_objects::wddm_resource_callbacks(device, cookie) {
        Ok(Some((_, callbacks))) => u8::from(callbacks.register_buffers != 0),
        Ok(None) => 0,
        Err(status) => return status,
    };
    let lease = match native_objects::retain_device_query(device, cookie) {
        Ok(lease) => lease,
        Err(status) => return status,
    };
    let mut requirements = AllocationRequirements::default();
    let queried = unsafe {
        ql_dx12_native_buffer_requirements(lease.adapter(), bytes, shared, &mut requirements)
    };
    let parent = unsafe { ql_dx12_native_parent_status(lease.adapter()) };
    let status = if parent < 0 {
        parent
    } else if queried < 0 {
        queried
    } else {
        native_objects::with_device_admission(device, cookie, || {
            unsafe { output.write(requirements) };
            Ok(())
        })
        .map_or_else(|status| status, |()| 0)
    };
    native_objects::release_device_query(lease);
    status
}

/// A borrowed exact-generation device-owned allocation; retirement excludes it.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_resources_allocation(
    device: usize,
    cookie: u64,
    resource: usize,
    resource_cookie: u64,
) -> u32 {
    with_registry(|r| {
        let Some(index)=r.pairs.iter().position(|p|p.state==State::Live &&
            p.device==device && p.device_cookie==cookie && p.resource==resource &&
            p.claim.resource_cookie==resource_cookie) else{return 0;};
        let Ok(pair)=current_pair(r,index) else{return 0;};
        let owner=if let Some((heap,generation))=pair.placement_parent{
            let parent=&r.pairs[heap];
            assert!(parent.state==State::Live && parent.claim.heap_cookie==generation && parent.references!=0);
            parent.wddm_owner
        }else{pair.wddm_owner};
        unsafe { ql_dx12_wddm_image_allocation(owner) }
    })
}

/// Return only a confirmed OS mapping of the exact live buffer generation.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_resources_gpuva(
    device: usize,
    cookie: u64,
    resource: usize,
    resource_cookie: u64,
) -> u64 {
    with_registry(|r| {
        let Some(index)=r.pairs.iter().position(|p|p.state==State::Live &&
            p.device==device && p.device_cookie==cookie && p.resource==resource &&
            p.claim.resource_cookie==resource_cookie) else{return 0;};
        current_pair(r,index).map_or(0,|pair|resource_gpuva(&pair))
    })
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
        let pair = registry.pairs.iter().find(|p| {
            p.state == State::Live && p.device == device && p.device_cookie == cookie
                && p.resource == resource && p.claim.resource_cookie == resource_cookie
                && p.parent.is_none() && !p.reserved
        }).ok_or(E_INVALIDARG)?;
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
            .pairs
            .iter()
            .position(|p| {
                p.state == State::Live
                    && p.device == device
                    && p.device_cookie == cookie
                    && p.heap == heap
                    && p.claim.heap_cookie == heap_cookie
            })
            .ok_or(E_INVALIDARG)?;
        let allocation=unsafe{ql_dx12_wddm_image_allocation(registry.pairs[index].wddm_owner)};
        if allocation==0{return Err(E_INVALIDARG);}
        // Logical placements, descriptors and closed recordings are not GPU
        // activity. Inspect the queue's existing accepted/uncertain owners.
        if operation>=2 && unsafe{ql_dx12_native_allocation_pending_locked(device,cookie,allocation,u8::from(!(operation==3 && registry.pairs[index].offered)))!=0}{return Err(BUSY);}
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let pair = &mut registry.pairs[index];
        if operation > 3
            || pair.operating
            || (operation <= 1 && pair.offered)
            // Residency refcounts belong to the physical allocation. Logical
            // resources, descriptors and reusable CPU recordings may stay alive
            // across Evict; applications fence GPU use before requesting it.
            // Persistent CPU mappings keep their VA across GPU residency changes.
            || (operation >= 2 && pair.maps != 0)
        {
            return Err(BUSY);
        }
        let allocation = unsafe { ql_dx12_wddm_image_allocation(pair.wddm_owner) };
        if allocation == 0 {
            return Err(E_INVALIDARG);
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
    let pair = &mut registry.pairs[lease.index];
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
        let pair = &mut registry.pairs[lease.index];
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

/// The caller holds the common policy lock and retains the native list device.
/// Only DEFAULT storage has states supplied by earlier unsubmitted GPU work;
/// UPLOAD/READBACK keep the fixed state and backing-usage contract they created.
pub unsafe fn buffer_has_default_state_locked(
    device: usize,
    cookie: u64,
    resource: usize,
    generation: u64,
) -> bool {
    let registry = unsafe { &*REGISTRY.0.get() };
    registry.pairs.iter().any(|p| {
        p.state == State::Live
            && p.device == device
            && p.device_cookie == cookie
            && p.resource == resource
            && p.claim.resource_cookie == generation
            && p.kind == resources::DEFAULT
    })
}
/// A command-local state point owns the exact DEFAULT buffer until its
/// recording generation is retired or its attempted work has actually quiesced.
/// Non-Copy, independent of ordinary per-region CopyLease ownership.
pub struct BufferStateLease {
    index: usize,
    pub resource: usize,
    pub resource_cookie: u64,
    pub initial: u32,
 }

/// Caller holds the common lock; state history retains this exact generation.
pub unsafe fn accept_buffer_state_locked(lease:&BufferStateLease){
    let pair=&mut unsafe{&mut *REGISTRY.0.get()}.pairs[lease.index];
    assert!(pair.state==State::Live && pair.resource==lease.resource && pair.claim.resource_cookie==lease.resource_cookie && pair.references!=0);
    pair.submitted=true;
}

pub fn retain_buffer_state(
    device: usize,
    cookie: u64,
    resource: usize,
    resource_cookie: u64,
) -> Result<BufferStateLease, i32> {
    with_registry(|registry| {
        let index = registry
            .pairs
            .iter()
            .position(|p| {
                p.state == State::Live
                    && p.device == device
                    && p.device_cookie == cookie
                    && p.resource == resource
                    && p.claim.resource_cookie == resource_cookie
            })
            .ok_or(E_INVALIDARG)?;
        let pair = &mut registry.pairs[index];
        // UPLOAD/READBACK have fixed states; only retained DEFAULT buffers may
        // participate in mutable command-local resource states.
        if pair.kind != resources::DEFAULT {
            return Err(E_INVALIDARG);
        }
        if pair.offered
            || pair.operating
            || pair.maps != 0
            || pair.references == u32::MAX
            || pair.exclusive_readback_write
        {
            return Err(BUSY);
        }
        pair.references += 1;
        if deferred_backing(pair){pair.recording_references+=1;}
        Ok(BufferStateLease {
            index,
            resource,
            resource_cookie,
            initial: buffer_execution_state(pair),
        })
    })
}

pub fn release_buffer_state(lease: BufferStateLease) {
    with_registry(|registry| {
        let pair = &mut registry.pairs[lease.index];
        assert!(
            pair.state == State::Live
                && pair.resource == lease.resource
                && pair.claim.resource_cookie == lease.resource_cookie
                && pair.references != 0,
            "exact DEFAULT state transaction pins its live resource"
        );
        pair.references -= 1;
        if deferred_backing(pair){assert!(pair.recording_references!=0);pair.recording_references-=1;}
    });
}

/// Unique retained exact buffer range resolved only from a confirmed Windows
/// GPU virtual mapping. Reserved ranges retain logical identities for replay.
/// Heap padding, stale/pending mappings and ambiguous spans
/// are not addressable. No synthetic address or Vulkan device address is used.
pub struct BufferRangeLease {
    pub address: u64,
    index: usize,
    pub resource: usize,
    pub resource_cookie: u64,
    pub adapter: usize,
    pub token: u64,
    pub offset: u64,
    pub bytes: u64,
    pub initial: u32,
    pub kind: u32,
    counter_readback_write: bool,
    logical_offset:u64,
    deferred:bool,
}
impl BufferRangeLease{
    #[allow(dead_code)]
    pub(crate) unsafe fn names_allocation_locked(&self,allocation:u32)->bool{
        unsafe{retained_names_span_locked(self.index,self.resource_cookie,self.logical_offset,self.bytes,allocation)}
    }
}

pub fn retain_buffer_range(
    device: usize,
    cookie: u64,
    address: u64,
    bytes: u64,
) -> Result<BufferRangeLease, i32> {
    if address == 0 || bytes == 0 || address.checked_add(bytes).is_none() {
        return Err(E_INVALIDARG);
    }
    native_objects::with_device_admission(device, cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let mut matched = None;
        for (index, pair) in registry.pairs.iter().enumerate() {
            if pair.state != State::Live || pair.device != device || pair.device_cookie != cookie {
                continue;
            }
            // This existing C observation is pure retained-owner metadata and
            // is already used by CheckResourceVirtualAddress under this lock.
            if pair.parent.is_some(){continue;}
            let base = resource_gpuva(pair);
            if base == 0 {
                continue;
            }
            let end = address.checked_add(bytes).ok_or(E_INVALIDARG)?;
            let mapped_end = base.checked_add(pair.heap_bytes).ok_or(E_INVALIDARG)?;
            if end <= base || address >= mapped_end {
                continue;
            }
            // Any second overlapping confirmed mapping is ambiguous, including
            // padding or a shorter mapping that cannot contain the whole view.
            if matched.is_some() || address < base {
                return Err(E_INVALIDARG);
            }
            let offset = address - base;
            if offset >= pair.resource_bytes || bytes > pair.resource_bytes - offset {
                return Err(E_INVALIDARG);
            }
            matched = Some((index, offset));
        }
        let (index, offset) = matched.ok_or(E_INVALIDARG)?;
        let pair = &mut registry.pairs[index];
        retain_pair_range(pair, index, address, offset, bytes)
    })
}

/// Descriptor tables identify a resource allocation directly, including a
/// buffer for which the runtime has not established a GPU virtual address.
pub fn retain_buffer_view_range(
    device: usize, cookie: u64, resource: usize, generation: u64, offset: u64, bytes: u64,
) -> Result<BufferRangeLease, i32> {
    retain_buffer_view_access(device,cookie,resource,generation,offset,bytes,false)
}
/// A counter is application storage in any heap class. Keep its exact four
/// bytes and use the existing public READBACK writer mapping contract.
pub fn retain_counter_view_range(device:usize,cookie:u64,resource:usize,generation:u64,offset:u64)->Result<BufferRangeLease,i32>{
    retain_buffer_view_access(device,cookie,resource,generation,offset,4,true)
}
pub fn counter_state_allows(kind:u32,state:u32)->bool{
    match kind {
        resources::DEFAULT=>buffer_state_allows(kind,state,UNORDERED_ACCESS),
        resources::UPLOAD=>state==GENERIC_READ,
        resources::READBACK=>state==COPY_DEST,
        _=>false,
    }
}
fn retain_buffer_view_access(device:usize,cookie:u64,resource:usize,generation:u64,offset:u64,bytes:u64,counter:bool)->Result<BufferRangeLease,i32>{
    native_objects::with_device_admission(device, cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let index = registry.pairs.iter().position(|pair| {
            pair.state == State::Live && pair.device == device && pair.device_cookie == cookie
                && pair.resource == resource && pair.claim.resource_cookie == generation
        }).ok_or(E_INVALIDARG)?;
        let current=current_pair(registry,index)?;
        let pair=&mut registry.pairs[index];
        // Descriptor identities store resource-relative offsets,not the
        // placement that happened to exist when the descriptor was created.
        if current.token==0 || current.offered{return Err(BUSY);}
        if counter && offset%4096!=0{return Err(E_INVALIDARG);}
        if bytes == 0 || offset >= pair.resource_bytes || bytes > pair.resource_bytes - offset {
            return Err(E_INVALIDARG);
        }
        let base = resource_gpuva(pair);
        let address = if base == 0 { 0 } else { base.checked_add(offset).ok_or(E_INVALIDARG)? };
        retain_pair_range_access(pair, index, address, offset, bytes, counter)
    })
}

fn retain_pair_range(
    pair: &mut Pair, index: usize, address: u64, offset: u64, bytes: u64,
) -> Result<BufferRangeLease, i32> {
    retain_pair_range_access(pair,index,address,offset,bytes,false)
}
fn retain_pair_range_access(pair:&mut Pair,index:usize,address:u64,offset:u64,bytes:u64,counter:bool)->Result<BufferRangeLease,i32>{
    let counter_readback_write=counter && pair.kind==resources::READBACK;
    if !matches!(pair.kind, resources::UPLOAD | resources::DEFAULT) && !counter_readback_write {
        return Err(E_INVALIDARG);
    }
    if pair.offered
        || pair.operating
        || (pair.maps != 0 && !(pair.upload_read_map && pair.kind == resources::UPLOAD) && !(counter_readback_write && pair.public_readback_map))
        || pair.references == u32::MAX
        || pair.exclusive_readback_write
    {
        return Err(BUSY);
    }
    pair.references += 1;
    if deferred_backing(pair){pair.recording_references+=1;}
    if counter_readback_write{pair.public_writer_references+=1;}
    Ok(BufferRangeLease {
        address,
        index,
        resource: pair.resource,
        resource_cookie: pair.claim.resource_cookie,
        adapter: pair.claim.adapter,
        token: pair.token,
        offset: pair.base_offset+offset,
        bytes,
        initial: buffer_execution_state(pair),
        kind: pair.kind,
        counter_readback_write,logical_offset:offset,deferred:deferred_backing(pair),
    })
}
/// Retain an address-to-logical-end read view without a caller-supplied size.
/// Root CBVs have only a GPUVA. First pin one real byte, then extend that same
/// unique lease under native admission and reject every overlapping confirmed
/// same-device mapping across the complete resulting view. Never expose heap
/// padding or resolve an OS GPUVA as a CPU/Vulkan address.
pub fn retain_buffer_tail(
    device: usize,
    cookie: u64,
    address: u64,
    maximum: u64,
) -> Result<BufferRangeLease, i32> {
    if maximum == 0 {
        return Err(E_INVALIDARG);
    }
    let mut lease = retain_buffer_range(device, cookie, address, 1)?;
    let extended = native_objects::with_device_admission(device, cookie, || {
        let registry = unsafe { &*REGISTRY.0.get() };
        let pair = &registry.pairs[lease.index];
        if pair.state != State::Live
            || pair.device != device
            || pair.device_cookie != cookie
            || pair.resource != lease.resource
            || pair.claim.resource_cookie != lease.resource_cookie
            || lease.logical_offset >= pair.resource_bytes
            || pair.references == 0
        {
            return Err(E_INVALIDARG);
        }
        let base = resource_gpuva(pair);
        if base == 0 || base.checked_add(lease.logical_offset) != Some(address) {
            return Err(E_INVALIDARG);
        }
        let bytes = (pair.resource_bytes - lease.logical_offset).min(maximum);
        let end = address.checked_add(bytes).ok_or(E_INVALIDARG)?;
        for (index, other) in registry.pairs.iter().enumerate() {
            if index == lease.index
                || other.state != State::Live
                || other.device != device
                || other.device_cookie != cookie
            {
                continue;
            }
            if other.parent.is_some(){continue;}
            let other_base = resource_gpuva(other);
            if other_base == 0 {
                continue;
            }
            let other_end = other_base
                .checked_add(other.heap_bytes)
                .ok_or(E_INVALIDARG)?;
            if address < other_end && other_base < end {
                return Err(E_INVALIDARG);
            }
        }
        Ok(bytes)
    });
    match extended {
        Ok(bytes) => {
            lease.bytes = bytes;
            Ok(lease)
        }
        Err(status) => {
            release_buffer_range(lease);
            Err(status)
        }
    }
}

pub fn retain_index_range(
    device: usize,
    cookie: u64,
    address: u64,
    bytes: u64,
) -> Result<BufferRangeLease, i32> {
    retain_buffer_range(device, cookie, address, bytes)
}
pub fn release_buffer_range(lease: BufferRangeLease) {
    release_index_range(lease);
}
pub fn release_index_range(lease: BufferRangeLease) {
    with_registry(|registry| {
        let pair = &mut registry.pairs[lease.index];
        assert!(
            pair.state == State::Live
                && pair.resource == lease.resource
                && pair.claim.resource_cookie == lease.resource_cookie
                && pair.references != 0,
            "exact index range pins its mapped allocation and Vulkan backing"
        );
        pair.references -= 1;
        if lease.deferred{assert!(deferred_backing(pair) && pair.recording_references!=0);pair.recording_references-=1;}
        if lease.counter_readback_write{
            assert!(pair.kind==resources::READBACK && pair.public_writer_references!=0);
            pair.public_writer_references-=1;
        }
    });
}

/// Reserved range owners keep a logical identity and interval across replay.
/// The queue mapping gate protects this current physical snapshot through work.
fn resolve_range_pair(lease:&BufferRangeLease,pair:&Pair)->Result<(u64,u64),i32>{
    if pair.state!=State::Live || pair.resource!=lease.resource || pair.claim.resource_cookie!=lease.resource_cookie || pair.references==0 ||
        lease.logical_offset.checked_add(lease.bytes).is_none_or(|end|end>pair.resource_bytes){return Err(E_INVALIDARG);}
    if pair.operating || pair.pending_mapping!=0 || pair.offered{return Err(BUSY);}
    if pair.token==0{return Err(E_INVALIDARG);}
    let offset=pair.base_offset.checked_add(lease.logical_offset).ok_or(E_INVALIDARG)?;
    unsafe{sparse_buffers::available_locked(pair,offset,lease.bytes)?;}
    Ok((pair.token,offset))
}
pub fn resolve_buffer_range(lease:&BufferRangeLease)->Result<(u64,u64),i32>{
    with_registry(|r|resolve_range_pair(lease,&current_pair(r,lease.index)?))
}

/// The submitting queue excludes mapping replacement until its GPU work ends.
fn resolve_reserved_span(index:usize,generation:u64,adapter:usize,logical_offset:u64,bytes:u64)->Result<(u64,u64),i32>{
    with_registry(|r|{
        let p=current_pair(r,index)?;
        assert!(p.state==State::Live && p.claim.resource_cookie==generation && p.claim.adapter==adapter && p.references!=0);
        if p.operating || p.pending_mapping!=0 || p.offered{return Err(BUSY);}
        if p.token==0 || logical_offset.checked_add(bytes).is_none_or(|end|end>p.resource_bytes){return Err(E_INVALIDARG);}
        let offset=p.base_offset.checked_add(logical_offset).ok_or(E_INVALIDARG)?;
        unsafe{sparse_buffers::available_locked(&p,offset,bytes)?;}
        Ok((p.token,offset))
    })
}
pub fn resolve_buffer_write(lease:&BufferWriteLease)->Result<(u64,u64),i32>{
    resolve_reserved_span(lease.index,lease.resource_cookie,lease.adapter,lease.logical_offset,lease.bytes)
}
pub fn resolve_indirect_read(lease:&IndirectReadLease)->Result<(u64,u64),i32>{
    resolve_reserved_span(lease.index,lease.resource_cookie,lease.adapter,lease.logical_offset,lease.bytes)
}
pub fn resolve_upload(lease:&UploadLease)->Result<(u64,u64),i32>{
    resolve_reserved_span(lease.index,lease.resource_cookie,lease.adapter,lease.logical_offset,lease.bytes)
}
impl BufferWriteLease{
    #[allow(dead_code)]
    pub(crate) unsafe fn names_allocation_locked(&self,allocation:u32)->bool{
        unsafe{retained_names_span_locked(self.index,self.resource_cookie,self.logical_offset,self.bytes,allocation)}
    }

    pub fn select_span(&mut self,delta:u64,bytes:u64){
        assert!(delta.checked_add(bytes).is_some_and(|end|end<=self.bytes));
        self.offset+=delta;self.logical_offset+=delta;self.bytes=bytes;
    }
}

/// Descriptor storage retains an exact resource generation without claiming a
/// command read/write interval. CPU Map remains legal while a descriptor exists;
/// actual command consumers acquire separate checked execution-range owners.
pub struct DescriptorBufferLease {
    range: BufferRangeLease,
    logical_offset:u64,
}
impl DescriptorBufferLease {
    pub fn logical_offset(&self)->u64{self.logical_offset}
    pub fn range(&self) -> &BufferRangeLease {
        &self.range
    }
}
pub fn retain_descriptor_buffer(
    device: usize,
    cookie: u64,
    resource: usize,
    resource_cookie: u64,
    address: u64,
    offset: u64,
    bytes: u64,
) -> Result<DescriptorBufferLease, i32> {
    retain_descriptor_buffer_inner(device, cookie, resource, resource_cookie, address, offset, bytes, false)
}
/// Application-owned UAV counter storage is legal in default, upload and
/// readback heaps. This does not expand the ordinary SRV/CBV descriptor classes.
pub fn retain_uav_counter_buffer(device: usize, cookie: u64, resource: usize, resource_cookie: u64, offset: u64) -> Result<DescriptorBufferLease, i32> {
    if resource == 0 || resource_cookie == 0 || offset % 4096 != 0 { return Err(E_INVALIDARG); }
    retain_descriptor_buffer_inner(device, cookie, resource, resource_cookie, 0, offset, 4, true)
}
fn retain_descriptor_buffer_inner(device: usize, cookie: u64, resource: usize,
    resource_cookie: u64, address: u64, offset: u64, bytes: u64, counter: bool,
) -> Result<DescriptorBufferLease, i32> {
    if bytes == 0
        || (resource == 0 && (resource_cookie != 0 || address == 0 || offset != 0))
        || (resource != 0 && (resource_cookie == 0 || address != 0))
    {
        return Err(E_INVALIDARG);
    }
    native_objects::with_device_admission(device, cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let mut found = None;
        for (index, pair) in registry.pairs.iter().enumerate() {
            if pair.state != State::Live || pair.device != device || pair.device_cookie != cookie {
                continue;
            }
            if resource==0 && pair.parent.is_some(){continue;}
            let base = resource_gpuva(pair);
            let actual_offset = if resource != 0 {
                if pair.resource != resource || pair.claim.resource_cookie != resource_cookie {
                    continue;
                }
                offset
            } else {
                if base == 0 {
                    continue;
                }
                let end = address.checked_add(bytes).ok_or(E_INVALIDARG)?;
                let mapped_end = base.checked_add(pair.heap_bytes).ok_or(E_INVALIDARG)?;
                if end <= base || address >= mapped_end {
                    continue;
                }
                if address < base {
                    return Err(E_INVALIDARG);
                }
                address - base
            };
            if found.is_some()
                || actual_offset >= pair.resource_bytes
                || bytes > pair.resource_bytes - actual_offset
            {
                return Err(E_INVALIDARG);
            }
            found = Some((index, actual_offset, base));
        }
        let (index, offset, base) = found.ok_or(E_INVALIDARG)?;
        let pair = &mut registry.pairs[index];
        if !matches!(pair.kind, resources::UPLOAD | resources::DEFAULT) && !(counter && pair.kind == resources::READBACK) {
            return Err(E_INVALIDARG);
        }
        if pair.offered
            || pair.operating
            || pair.exclusive_readback_write
            || pair.descriptor_references == u32::MAX
        {
            return Err(BUSY);
        }
        let address = if base == 0 {
            0
        } else {
            base.checked_add(offset).ok_or(E_INVALIDARG)?
        };
        pair.descriptor_references += 1;
        Ok(DescriptorBufferLease {
            logical_offset:offset,
            range: BufferRangeLease {
                address,
                index,
                resource: pair.resource,
                resource_cookie: pair.claim.resource_cookie,
                adapter: pair.claim.adapter,
                token: pair.token,
                offset: pair.base_offset+offset,
                bytes,
                initial: buffer_execution_state(pair),
                kind: pair.kind,
                counter_readback_write:false,logical_offset:offset,deferred:false,
            },
        })
    })
}
pub fn release_descriptor_buffer(lease: DescriptorBufferLease) {
    with_registry(|registry| {
        let pair = &mut registry.pairs[lease.range.index];
        assert!(
            pair.state == State::Live
                && pair.resource == lease.range.resource
                && pair.claim.resource_cookie == lease.range.resource_cookie
                && pair.descriptor_references != 0,
            "descriptor pins exact buffer generation"
        );
        pair.descriptor_references -= 1;
    });
}

/// A retained destination span for native query results or raw UAV clears.
/// Like public copies, multiple ordered writes may share the resource;
/// every lease independently prevents retirement until its recording or
/// detached pending owner is released after completion or safe drain. Public
/// coherent READBACK maps may coexist with COPY_DEST writes; UAV clears require
/// DEFAULT storage. Public writer references remain separate from private
/// writers so the original mapping exclusions stay intact. Applications
/// synchronize CPU reads with actual completion.
pub struct BufferWriteLease {
    index: usize,
    resource_cookie: u64,
    pub adapter: usize,
    pub token: u64,
    pub offset: u64,
    pub bytes: u64,
    logical_offset:u64,deferred:bool,
}
pub fn retain_query_write(
    device: usize,
    device_cookie: u64,
    resource: usize,
    resource_cookie: u64,
    offset: u64,
    bytes: u64,
    state: Option<u32>,
) -> Result<BufferWriteLease, i32> {
    retain_buffer_write(
        device,
        device_cookie,
        resource,
        resource_cookie,
        offset,
        bytes,
        state,
        COPY_DEST,
        8,
    )
}
pub fn retain_uav_clear_write(
    device: usize,
    device_cookie: u64,
    resource: usize,
    resource_cookie: u64,
    offset: u64,
    bytes: u64,
    state: Option<u32>,
) -> Result<BufferWriteLease, i32> {
    retain_buffer_write(
        device,
        device_cookie,
        resource,
        resource_cookie,
        offset,
        bytes,
        state,
        UNORDERED_ACCESS,
        1,
    )
}
pub fn retain_texture_destination(
    device: usize,
    device_cookie: u64,
    resource: usize,
    resource_cookie: u64,
    offset: u64,
    bytes: u64,
    state: Option<u32>,
) -> Result<BufferWriteLease, i32> {
    // The texture footprint already validates the format's texel alignment.
    // Query-result alignment must not constrain an offset within a placed row.
    retain_buffer_write(
        device,
        device_cookie,
        resource,
        resource_cookie,
        offset,
        bytes,
        state,
        COPY_DEST,
        1,
    )
}
fn retain_buffer_write(
    device: usize,
    device_cookie: u64,
    resource: usize,
    resource_cookie: u64,
    offset: u64,
    bytes: u64,
    state: Option<u32>,
    required: u32,
    alignment: u64,
) -> Result<BufferWriteLease, i32> {
    if offset % alignment != 0 {
        return Err(E_INVALIDARG);
    }
    native_objects::with_device_admission(device, device_cookie, || {
        let r = unsafe { &mut *REGISTRY.0.get() };
        let index = r
            .pairs
            .iter()
            .position(|p| {
                p.state == State::Live
                    && p.device == device
                    && p.device_cookie == device_cookie
                    && p.resource == resource
                    && p.claim.resource_cookie == resource_cookie
            })
            .ok_or(E_INVALIDARG)?;
        let p = &mut r.pairs[index];
        if !(p.kind == resources::DEFAULT
            || (required == COPY_DEST && p.kind == resources::READBACK))
            || !buffer_state_allows(p.kind, state.unwrap_or(buffer_execution_state(p)), required)
            || offset
                .checked_add(bytes)
                .is_none_or(|end| end > p.resource_bytes)
        {
            return Err(E_INVALIDARG);
        }
        if p.offered
            || p.operating
            || (bytes != 0
                && p.maps != 0
                && !(p.public_readback_map && p.kind == resources::READBACK))
            || p.references == u32::MAX
            || p.exclusive_readback_write
        {
            return Err(BUSY);
        }
        p.references += 1;
        if deferred_backing(p){p.recording_references+=1;}
        p.public_writer_references = p
            .public_writer_references
            .checked_add(1)
            .expect("public writer count is a subset of resource references");
        Ok(BufferWriteLease {
            index,
            resource_cookie,
            adapter: p.claim.adapter,
            token: p.token,
            offset: p.base_offset+offset,logical_offset:offset,deferred:deferred_backing(p),
            bytes,
        })
    })
}

pub fn release_buffer_write(lease: BufferWriteLease) {
    with_registry(|r| {
        let p = &mut r.pairs[lease.index];
        assert!(
            p.state == State::Live
                && p.claim.resource_cookie == lease.resource_cookie
                && p.claim.adapter == lease.adapter
                && (lease.deferred || p.token == lease.token)
                && p.references != 0
                && p.public_writer_references != 0
                && !p.exclusive_readback_write,
            "query destination pins exact live resource until actual work quiesces"
        );
        p.references -= 1;
        if lease.deferred{assert!(deferred_backing(p) && p.recording_references!=0);p.recording_references-=1;}
        p.public_writer_references -= 1;
    });
}

pub const INDIRECT_ARGUMENT: u32 = 0x200;
/// One exact opaque resource span read by the GPU indirect-command stage. No
/// GPUVA reinterpretation, CPU argument inspection, or allocation-padding view.
pub struct IndirectReadLease {
    index: usize,
    resource_cookie: u64,
    pub adapter: usize,
    pub token: u64,
    pub offset: u64,
    pub bytes: u64,
    logical_offset:u64,deferred:bool,
}
impl IndirectReadLease{
    #[allow(dead_code)]
    pub(crate) unsafe fn names_allocation_locked(&self,allocation:u32)->bool{
        unsafe{retained_names_span_locked(self.index,self.resource_cookie,self.logical_offset,self.bytes,allocation)}
    }
}

pub fn retain_indirect_read(
    device: usize,
    device_cookie: u64,
    resource: usize,
    resource_cookie: u64,
    offset: u64,
    bytes: u64,
    state: Option<u32>,
) -> Result<IndirectReadLease, i32> {
    retain_gpu_buffer_read(device,device_cookie,resource,resource_cookie,offset,bytes,state,false)
}
pub fn retain_predicate_read(device:usize,device_cookie:u64,resource:usize,resource_cookie:u64,offset:u64,state:Option<u32>)->Result<IndirectReadLease,i32>{
    if offset%8!=0{return Err(E_INVALIDARG);}
    retain_gpu_buffer_read(device,device_cookie,resource,resource_cookie,offset,8,state,true)
}
fn retain_gpu_buffer_read(device:usize,device_cookie:u64,resource:usize,resource_cookie:u64,offset:u64,bytes:u64,state:Option<u32>,predicate:bool)->Result<IndirectReadLease,i32>{
    if offset%4!=0{return Err(E_INVALIDARG);}
    native_objects::with_device_admission(device, device_cookie, || {
        let r = unsafe { &mut *REGISTRY.0.get() };
        let index = r
            .pairs
            .iter()
            .position(|p| {
                p.state == State::Live
                    && p.device == device
                    && p.device_cookie == device_cookie
                    && p.resource == resource
                    && p.claim.resource_cookie == resource_cookie
            })
            .ok_or(E_INVALIDARG)?;
        let p = &mut r.pairs[index];
        if !(matches!(p.kind, resources::DEFAULT | resources::UPLOAD) || (predicate && p.kind==resources::READBACK))
            || (!(predicate && p.kind==resources::READBACK) && !buffer_state_allows(p.kind, state.unwrap_or(buffer_execution_state(p)), INDIRECT_ARGUMENT))
            || offset
                .checked_add(bytes)
                .is_none_or(|end| end > p.resource_bytes)
        {
            return Err(E_INVALIDARG);
        }
        if p.offered
            || p.operating
            || (p.maps != 0 && !(p.upload_read_map && p.kind == resources::UPLOAD) && !(predicate && p.public_readback_map && p.kind==resources::READBACK))
            || p.references == u32::MAX
            || p.exclusive_readback_write
        {
            return Err(BUSY);
        }
        p.references += 1;
        if deferred_backing(p){p.recording_references+=1;}
        Ok(IndirectReadLease {
            index,
            resource_cookie,
            adapter: p.claim.adapter,
            token: p.token,
            offset: p.base_offset+offset,logical_offset:offset,deferred:deferred_backing(p),
            bytes,
        })
    })
}
pub fn release_indirect_read(lease: IndirectReadLease) {
    with_registry(|r| {
        let p = &mut r.pairs[lease.index];
        assert!(
            p.state == State::Live
                && p.claim.resource_cookie == lease.resource_cookie
                && p.claim.adapter == lease.adapter
                && (lease.deferred || p.token == lease.token)
                && p.references != 0,
            "indirect GPU read retains exact resource generation"
        );
        p.references -= 1;
        if lease.deferred{assert!(deferred_backing(p) && p.recording_references!=0);p.recording_references-=1;}
    });
}

pub fn retain_stream_output_write(device:usize,cookie:u64,range:&BufferRangeLease,state:Option<u32>)->Result<BufferWriteLease,i32>{
 if state.unwrap_or(range.initial)!=STREAM_OUT{return Err(E_INVALIDARG);}
 retain_buffer_write(device,cookie,range.resource,range.resource_cookie,range.logical_offset,range.bytes,state,STREAM_OUT,4)
}

#[cfg(test)]
mod standalone_heap_tests {
    use super::*;
    fn shape()->Shape{Shape{heap_bytes:3*HEAP_ALIGNMENT,alignment:HEAP_ALIGNMENT,heap_flags:HEAP_BUFFERS,memory_pool:MEMORY_L1,cpu_page:CPU_NOT_AVAILABLE,..Shape::default()}}
    #[test] fn public_gpu_only_system_buffer_keeps_cpu_access_disabled(){
        let s=Shape{memory_pool:MEMORY_L0,..shape()};let p=heap_plan(&s).unwrap();
        assert_eq!((p.pool,p.kind,p.required_properties,p.mappable),(MEMORY_L0,resources::DEFAULT,0,false));
        let r=Shape{width:s.heap_bytes,resource_type:RESOURCE_BUFFER,height:1,depth:1,mips:1,samples:1,layout:ROW_MAJOR,..s};
        for state in [0,COPY_DEST,COPY_SOURCE,GENERIC_READ,UNORDERED_ACCESS,STREAM_OUT] {
            let r=Shape{initial_state:state,..r};assert!(plan(&r).is_none());
            let p=public_plan(&r).unwrap();assert_eq!((p.pool,p.kind,p.mappable),(MEMORY_L0,resources::DEFAULT,false));
        }
        for class in [HEAP_RT_DS,HEAP_NON_RT_DS,HEAP_TEXTURES]{let p=heap_plan(&Shape{heap_flags:class,..s}).unwrap();assert_eq!((p.pool,p.kind,p.mappable),(MEMORY_L0,resources::DEFAULT,false));}
    }
    #[test] fn public_buffer_preserves_real_padded_footprint_and_logical_width(){
        let s=Shape{heap_bytes:2*HEAP_ALIGNMENT,width:257,resource_type:RESOURCE_BUFFER,height:1,depth:1,mips:1,samples:1,layout:ROW_MAJOR,initial_state:COPY_DEST,..shape()};
        assert!(plan(&s).is_none());let p=public_plan(&s).unwrap();assert_eq!((p.heap_bytes,p.resource_bytes),(2*HEAP_ALIGNMENT,257));
        for bad in [Shape{heap_bytes:HEAP_ALIGNMENT-1,..s},Shape{heap_bytes:0,..s},Shape{heap_bytes:resources::NATIVE_MAX_ALLOCATION_BYTES+HEAP_ALIGNMENT,..s}]{assert!(public_plan(&bad).is_none());}
    }
    #[test]fn standalone_backing_has_no_resource_description(){let s=shape();let p=heap_plan(&s).unwrap();assert_eq!((p.heap_bytes,p.resource_bytes,p.kind,p.mappable),(3*HEAP_ALIGNMENT,3*HEAP_ALIGNMENT,resources::DEFAULT,false));assert!(public_plan(&s).is_none());let wb=Shape{memory_pool:MEMORY_L0,cpu_page:CPU_WRITE_BACK,..s};let p=heap_plan(&wb).unwrap();assert_eq!((p.kind,p.mappable,p.required_properties),(resources::READBACK,true,resources::HOST_CACHED));}
    #[test]
    fn public_upload_requires_uncached_coherent_memory_and_keeps_private_v1_frozen() {
        let mut s=shape();s.memory_pool=MEMORY_L0;s.cpu_page=CPU_WRITE_COMBINE;
        let heap=heap_plan(&s).unwrap();
        assert_eq!((heap.kind,heap.required_properties,heap.mappable),(resources::UPLOAD,resources::REQUIRE_WRITE_COMBINED,true));
        s.width=s.heap_bytes;s.resource_type=RESOURCE_BUFFER;s.height=1;s.depth=1;s.mips=1;s.samples=1;s.layout=ROW_MAJOR;
        for state in [GENERIC_READ,COPY_SOURCE,VERTEX_BUFFER,PIXEL_SHADER_RESOURCE|NON_PIXEL_SHADER_RESOURCE] {
            s.initial_state=state;assert!(plan(&s).is_none());
            let p=public_plan(&s).unwrap();assert_eq!((p.kind,p.required_properties),(resources::UPLOAD,resources::REQUIRE_WRITE_COMBINED));
        }
        for state in [0,COPY_DEST,UNORDERED_ACCESS,STREAM_OUT,GENERIC_READ|COPY_DEST] {s.initial_state=state;assert!(public_plan(&s).is_none());}
        s.initial_state=GENERIC_READ;s.memory_pool=MEMORY_L1;assert!(public_plan(&s).is_none());
    }
    #[test]
    fn reserved_buffers_admit_resource_geometry_without_heap_properties() {
        let s=Shape{width:1,resource_type:RESOURCE_BUFFER,height:1,depth:1,mips:1,samples:1,layout:ROW_MAJOR,..Shape::default()};
        for (width,rounded) in [(1,65536),(65537,131072),(1<<30,1<<30)] {
            for state in [0,COPY_SOURCE,COPY_DEST,UNORDERED_ACCESS,GENERIC_READ] {
                let p=reserved_plan(&Shape{width,initial_state:state,..s}).unwrap();assert_eq!((p.heap_bytes,p.resource_bytes,p.kind),(rounded,width,resources::DEFAULT));
            }
        }
        for bad in [Shape{width:0,..s},Shape{width:(1<<30)+1,..s},Shape{reuse:1,..s},Shape{format:28,..s},Shape{resource_type:2,..s}] {assert!(reserved_plan(&bad).is_none());}
    }
    #[test]
    fn texture_heap_classes_keep_alignment_and_gpu_only_backing_contracts() {
        for class in [HEAP_RT_DS,HEAP_NON_RT_DS,HEAP_TEXTURES] {
            for alignment in [0,HEAP_ALIGNMENT,MSAA_HEAP_ALIGNMENT] {
                let s=Shape{heap_flags:class,alignment,..shape()};let p=heap_plan(&s).unwrap();
                assert_eq!((p.kind,p.required_properties,p.heap_bytes,p.mappable),(resources::DEFAULT,0,s.heap_bytes,false));
                assert!(public_plan(&s).is_none());
            }
            for s in [Shape{heap_flags:class,alignment:4096,..shape()},
                      Shape{heap_flags:class,memory_pool:MEMORY_L0,cpu_page:CPU_WRITE_BACK,..shape()},
                      Shape{heap_flags:class,width:64,..shape()}] {assert!(heap_plan(&s).is_none());}
        }
    }
    #[test]fn heap_only_does_not_admit_resource_fields_or_unimplemented_heap_classes(){for s in [Shape{resource_type:RESOURCE_BUFFER,..shape()},Shape{width:16,..shape()},Shape{heap_bytes:HEAP_ALIGNMENT+1,..shape()},Shape{heap_flags:0,..shape()},Shape{cpu_page:3,memory_pool:MEMORY_L0,..shape()}]{assert!(heap_plan(&s).is_none());}}
}

#[cfg(test)]
mod shared_description_tests {
    use super::*;
    use shared_allocation_contract::{AllocationDesc,NativeBufferShare,NativeBufferAllocationDesc,
        PRIVATE_MAGIC,PRIVATE_VERSION,NATIVE_BUFFER_SHARE_MAGIC,NATIVE_BUFFER_SHARE_VERSION};
    fn record(pool:u32,page:u32,kind:u32,usage:u32,width:u64)->NativeBufferAllocationDesc {
        NativeBufferAllocationDesc {
            allocation:AllocationDesc {magic:PRIVATE_MAGIC,version:PRIVATE_VERSION,bytes:65536,
                width:0,height:0,kind:shared_allocation_contract::RESOURCE_BUFFER,shared_id:73,
                logical_bytes:65536,pitch:0,format:0,image_format:0,levels:0,layers:0,
                primary_format:0,refresh_numerator:0,refresh_denominator:0,reserved:0},
            native:NativeBufferShare {magic:NATIVE_BUFFER_SHARE_MAGIC,version:NATIVE_BUFFER_SHARE_VERSION,
                heap_bytes:65536,alignment:65536,width,allocation_size:65536,memory_pool:pool,cpu_page:page,
                heap_flags:HEAP_BUFFERS,creation_node:1,visible_node:1,buffer_kind:kind,memory_type_index:7,
                buffer_usage:usage,..NativeBufferShare::default()},
        }
    }
    #[test]
    fn shared_texture_heap_preserves_class_alignment_and_nonresource_identity() {
        for class in [HEAP_RT_DS,HEAP_NON_RT_DS,HEAP_TEXTURES] {
            let mut d=record(MEMORY_L1,CPU_NOT_AVAILABLE,resources::DEFAULT,0x201f3,0);
            d.native.heap_flags=class;d.native.alignment=MSAA_HEAP_ALIGNMENT;
            let (s,f)=shared_buffer_description(&d,0).unwrap();
            assert_eq!((s.heap_flags,s.alignment,s.width,s.resource_type),(class,MSAA_HEAP_ALIGNMENT,0,0));
            assert_eq!((f.kind,f.byte_size,f.memory_type_index),(resources::DEFAULT,65536,7));
            d.native.width=257;assert!(shared_buffer_description(&d,0).is_none());
        }
    }
    #[test]
    fn opened_buffer_description_preserves_original_shape_and_import_facts() {
        for (pool,page,kind,usage,state) in [
            (MEMORY_L1,CPU_NOT_AVAILABLE,resources::DEFAULT,0x219f3,0),
            (MEMORY_L0,CPU_NOT_AVAILABLE,resources::DEFAULT,0x201ff,0),
            (MEMORY_L0,CPU_WRITE_BACK,resources::UPLOAD,0x201f1,GENERIC_READ),
            (MEMORY_L0,CPU_WRITE_BACK,resources::READBACK,0x20023,COPY_DEST),
            (MEMORY_L0,CPU_WRITE_COMBINE,resources::UPLOAD,0x201f1,COPY_SOURCE),
        ] {
            let d=record(pool,page,kind,usage,257);
            let (s,f)=shared_buffer_description(&d,state).unwrap();
            assert_eq!((s.heap_bytes,s.width,s.initial_state,s.resource_type),(65536,257,state,RESOURCE_BUFFER));
            assert_eq!((s.creation_node,s.visible_node,s.cpu_page),(1,1,page));
            assert_eq!((f.byte_size,f.allocation_size,f.kind,f.memory_type_index,f.usage),(65536,65536,kind,7,usage));
            assert!(shared_buffer_description(&d,COPY_DEST|COPY_SOURCE).is_none());
        }
    }
    #[test]
    fn opened_heaps_have_no_synthetic_resource_and_memory_roles_cannot_change() {
        for d in [record(1,0,1,0x201f3,0),record(0,2,3,0x20023,0),record(0,1,2,0x201f1,0)] {
            let (s,f)=shared_buffer_description(&d,0).unwrap();
            assert_eq!((s.width,s.resource_type,s.height,s.initial_state),(0,0,0,0));
            assert_eq!(f.kind,d.native.buffer_kind);
        }
        assert!(shared_buffer_description(&record(0,2,3,0x20023,257),COPY_SOURCE).is_none());
        assert!(shared_buffer_description(&record(0,2,2,0x201f1,257),COPY_DEST).is_none());
        let mut d=record(1,0,1,0x201f3,257);d.native.version+=1;
        assert!(shared_buffer_description(&d,0).is_none());
    }
}

#[cfg(test)]
mod copy_rebinding_tests {
    use super::*;
    fn resource(cookie:u64,token:u64,offset:u64)->Pair{
        Pair{state:State::Live,claim:ExternalChildLease{adapter:73,resource_cookie:cookie,..ExternalChildLease::default()},
            token,base_offset:offset,resource_bytes:256,kind:resources::DEFAULT,references:1,..Pair::vacant()}
    }
    fn recording()->CopyLease{
        CopyLease{public_readback_write:false,unified:true,source:0,destination:1,adapter:73,
            source_cookie:11,destination_cookie:22,source_logical_offset:8,destination_logical_offset:16,
            source_token:111,destination_token:222,source_offset:999,destination_offset:999,bytes:32}
    }
    #[test]
    fn a_recorded_logical_copy_follows_new_backing_and_rebases_each_offset_once(){
        let copy=recording();let mut src=resource(11,41,65536);let mut dst=resource(22,42,131072);
        let first=resolve_copy_pair(&copy,&src,&dst).unwrap();
        assert_eq!((first.source_token,first.destination_token,first.source_offset,first.destination_offset,first.bytes),(41,42,65544,131088,32));
        src.token=51;src.base_offset=1<<20;dst.token=52;dst.base_offset=2<<20;
        let replay=resolve_copy_pair(&copy,&src,&dst).unwrap();
        assert_eq!((replay.source_token,replay.destination_token,replay.source_offset,replay.destination_offset,replay.bytes),(51,52,(1<<20)+8,(2<<20)+16,32));
        assert_eq!((copy.source_token,copy.destination_token,copy.source_offset,copy.destination_offset),(111,222,999,999));
    }
    #[test]
    fn late_resolution_rejects_missing_or_replaced_backing_and_checks_current_physical_aliases(){
        let copy=recording();let mut src=resource(11,41,65536);let mut dst=resource(22,42,131072);
        src.token=0;assert!(matches!(resolve_copy_pair(&copy,&src,&dst),Err(E_INVALIDARG)));
        src.token=41;src.claim.resource_cookie=99;assert!(matches!(resolve_copy_pair(&copy,&src,&dst),Err(E_INVALIDARG)));
        src.claim.resource_cookie=11;dst.token=41;dst.base_offset=65536;
        assert!(matches!(resolve_copy_pair(&copy,&src,&dst),Err(E_INVALIDARG)));
        dst.base_offset=65536+64;
        let bound=resolve_copy_pair(&copy,&src,&dst).unwrap();
        assert_eq!((bound.source_offset,bound.destination_offset,bound.bytes),(65544,65616,32));
    }
}
