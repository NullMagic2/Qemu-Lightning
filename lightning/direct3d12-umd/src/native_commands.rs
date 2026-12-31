//! Module: lightning.direct3d12_umd.native_commands
//! Purpose: Own genuine native COPY, COMPUTE and DIRECT command histories.
//! Created: 2026-10-24
//! Architecture: Rust retains typed allocator/resource/runtime identities, while
//! native transfer records actual Vulkan work from the retained allocator pool.
//! Only observed completion or explicit safe drain permits pending retirement.
use crate::native_descriptors::{self, RtvLease};
use crate::native_images::{self, ImageLease};
use crate::native_objects::{self, AllocatorLease, KIND_COMMAND_LIST, KIND_COMMAND_QUEUE};
use crate::native_pipelines::{self, ComputePipelineLease, GraphicsPipelineLease};
use crate::native_resources::{self, CopyLease};
use crate::native_signatures;
use crate::native_shaders::{self, EmptyRootBindingLease};
use crate::native_transfer::TransferResult;
use crate::transfer::TransferCommand;
use core::cell::UnsafeCell;
#[path="native_command_bundles.rs"]
mod bundles;
#[path="native_image_tiles.rs"]
mod image_tiles;

pub const BUNDLE_VERSION: u32 = 1;
pub const COMPUTE_BUNDLE_VERSION: u32 = 1;
pub const DIRECT_BUNDLE_VERSION: u32 = 1;
pub const DRAW_BUNDLE_VERSION: u32 = 1;
pub const DRAW_VERTEX_COUNT: u32 = 3;
pub const DRAW_INSTANCE_COUNT: u32 = 1;
// Internal by-value snapshot. Existing private DirectState and bundle layouts
// remain unchanged; genuine R0 callers use the full non-indexed scalar payload.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DrawArguments {
    pub vertices: u32,
    pub instances: u32,
    pub first_vertex: u32,
    pub first_instance: u32,
}
pub fn visit_draw_arguments(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields { ($($name:ident),*) => { $(field(stringify!($name), "u32", core::mem::offset_of!(DrawArguments, $name));)* }; }
    fields!(vertices, instances, first_vertex, first_instance);
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct IndexedArguments {
    pub count: u32,
    pub instances: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    pub first_instance: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct IndexedWork {
    pub buffer_token: u64,
    pub offset: u64,
    pub bytes: u64,
    pub format: u32,
    pub reserved: u32,
    pub count: u32,
    pub instances: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    pub first_instance: u32,
    pub reserved1: u32,
}
pub fn visit_indexed_work(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields {($($name:ident:$kind:ident),*)=>{$(field(stringify!($name),stringify!($kind),core::mem::offset_of!(IndexedWork,$name));)*};}
    fields!(buffer_token:u64,offset:u64,bytes:u64,format:u32,reserved:u32,count:u32,instances:u32,first_index:u32,base_vertex:i32,first_instance:u32,reserved1:u32);
}
struct IndexBinding {
    range: native_resources::BufferRangeLease,
    format: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VertexViewInput {
    pub address: u64,
    pub bytes: u32,
    pub stride: u32,
}
pub fn visit_vertex_view_input(mut field: impl FnMut(&str, &str, usize)) {
    field(
        "address",
        "u64",
        core::mem::offset_of!(VertexViewInput, address),
    );
    field(
        "bytes",
        "u32",
        core::mem::offset_of!(VertexViewInput, bytes),
    );
    field(
        "stride",
        "u32",
        core::mem::offset_of!(VertexViewInput, stride),
    );
}
#[repr(C)]
#[derive(Clone,Copy,Default)]
pub struct StreamOutputView {pub address:u64,pub bytes:u64,pub counter:u64}
pub fn visit_stream_output_view(mut f:impl FnMut(&str,&str,usize)){for (n,o) in [("address",0),("bytes",8),("counter",16)]{f(n,"u64",o);}}
#[repr(C)]
#[derive(Clone,Copy,Default)]
pub struct StreamOutputWork {pub buffer_token:u64,pub offset:u64,pub bytes:u64,pub counter_token:u64,pub counter_offset:u64}
pub fn visit_stream_output_work(mut f:impl FnMut(&str,&str,usize)){for (n,o) in [("buffer_token",0),("offset",8),("bytes",16),("counter_token",24),("counter_offset",32)]{f(n,"u64",o);}}
struct StreamOutputCapture {data:native_resources::BufferWriteLease,counter:native_resources::BufferWriteLease}
fn release_stream_output(capture:StreamOutputCapture){native_resources::release_buffer_write(capture.data);native_resources::release_buffer_write(capture.counter);}
fn retain_stream_output(slot:usize,device:usize,cookie:u64,view:StreamOutputView)->Result<StreamOutputCapture,i32>{
 let mut writes:[Option<native_resources::BufferWriteLease>;2]=[None,None];
 for (i,address,bytes) in [(0,view.address,view.bytes),(1,view.counter,4)]{
  let result=(||{let range=native_resources::retain_buffer_range(device,cookie,address,bytes)?;
   let state=with_registry(|r|buffer_use_state_for(&r.lists[slot],range.resource,range.resource_cookie,native_resources::STREAM_OUT));
   let result=native_resources::retain_stream_output_write(device,cookie,&range,state);native_resources::release_buffer_range(range);result})();
  match result{Ok(write)=>writes[i]=Some(write),Err(e)=>{for w in writes.into_iter().flatten(){native_resources::release_buffer_write(w);}return Err(e);}}
 }
 Ok(StreamOutputCapture{data:writes[0].take().unwrap(),counter:writes[1].take().unwrap()})
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VertexWork {
    pub buffer_token: u64,
    pub offset: u64,
    pub bytes: u64,
    pub slot: u32,
    pub stride: u32,
}
pub fn visit_vertex_work(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields {($($name:ident:$kind:ident),*)=>{$(field(stringify!($name),stringify!($kind),core::mem::offset_of!(VertexWork,$name));)*};}
    fields!(buffer_token:u64,offset:u64,bytes:u64,slot:u32,stride:u32);
}
struct VertexBindingNode {
    next: usize,
    work: VertexWork,
    // A consumed unbound slot owns its node but no resource. It must still
    // issue an explicit null Vulkan binding so stale command state cannot leak.
    range: Option<native_resources::BufferRangeLease>,
}
#[derive(Default)]
struct VertexBindings {
    head: usize,
    tail: usize,
    count: u32,
}
impl VertexBindings {
    const fn new() -> Self {
        Self {
            head: 0,
            tail: 0,
            count: 0,
        }
    }
    fn append(&mut self, node: usize) {
        assert!(node != 0 && self.count < 32);
        unsafe {
            (*(node as *mut VertexBindingNode)).next = 0;
        }
        if self.tail == 0 {
            self.head = node;
        } else {
            unsafe {
                (*(self.tail as *mut VertexBindingNode)).next = node;
            }
        }
        self.tail = node;
        self.count += 1;
    }
    fn find(&self, slot: u32) -> Option<&VertexBindingNode> {
        let mut next = self.head;
        for _ in 0..self.count {
            let node = unsafe { &*(next as *const VertexBindingNode) };
            if node.work.slot == slot {
                return Some(node);
            }
            next = node.next;
        }
        None
    }
}
fn release_vertex_bindings(bindings: VertexBindings) {
    let mut next = bindings.head;
    for _ in 0..bindings.count {
        assert!(next != 0);
        let pointer = next as *mut VertexBindingNode;
        let node = unsafe { pointer.read() };
        next = node.next;
        if let Some(range) = node.range {
            native_resources::release_buffer_range(range);
        }
        unsafe {
            ql_dx12_native_recording_free(pointer.cast());
        }
    }
    assert!(next == 0);
}
fn retain_vertex_binding(
    device: usize,
    cookie: u64,
    slot: u32,
    view: VertexViewInput,
) -> Result<usize, i32> {
    let range = if view.address == 0 && view.bytes == 0 {
        None
    } else {
        Some(native_resources::retain_buffer_range(
            device,
            cookie,
            view.address,
            u64::from(view.bytes),
        )?)
    };
    let memory =
        unsafe { ql_dx12_native_recording_allocate(core::mem::size_of::<VertexBindingNode>()) }
            as *mut VertexBindingNode;
    if memory.is_null() {
        if let Some(range) = range {
            native_resources::release_buffer_range(range);
        }
        return Err(NO_MEMORY);
    }
    let work = match range.as_ref() {
        Some(range) => VertexWork {
            buffer_token: range.token,
            offset: range.offset,
            bytes: range.bytes,
            slot,
            stride: view.stride,
        },
        None => VertexWork {
            slot,
            ..VertexWork::default()
        },
    };
    unsafe {
        memory.write(VertexBindingNode {
            next: 0,
            work,
            range,
        });
    }
    Ok(memory as usize)
}
/// Pending recording ownership pins the entire immutable unique read chain.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_vertex_work(node: usize, output: *mut VertexWork) -> usize {
    let node = unsafe { &*(node as *const VertexBindingNode) };
    unsafe {
        output.write(node.work);
    }
    node.next
}
// POD normalized execution snapshots contain borrowed handles only. Every
// handle is backed by an independent unique owner in the corresponding node.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CbvWork {
    pub buffer_token: u64,
    pub view_owner: usize,
    pub offset: u64,
    pub bytes: u64,
    pub parameter: u32,
    pub word_offset: u32,
    pub required_bytes: u32,
    pub kind: u32,
    pub format: u32,
    pub mapping:u32,
}
/// Immutable resource-state facts at the consuming Draw/Dispatch, rather than
/// the final list state or descriptor contents frozen at recording time. Exact
/// BufferStateRecording owners travel with this entire recording generation.
struct TableKey {
    shader_stride: u16,
    shader_format: u16,
    shader_image_shape:u16,
    access:u16,
    sampler_comparison:Option<bool>,
    array_element:u32,
    required_state: u32,
    heap: native_descriptors::ShaderHeapLease,
    handle: u64,
    offset: u32,
    states: usize,
    image_states:usize,
    public_image_states:bool,
}
#[repr(C)]
#[derive(Default)]
struct CounterFaultIdentity{device:usize,cookie:u64}
struct CbvBindingNode {
    next: usize,
    work: CbvWork,
    range: Option<native_resources::BufferRangeLease>,
    table: Option<TableKey>,
    slot: Option<native_descriptors::DescriptorSlotLease>,
    sampled_slot: Option<native_descriptors::SampledDescriptorLease>,
    static_root:Option<native_shaders::EmptyRootBindingLease>,
    counter_fault:CounterFaultIdentity,
}
#[derive(Default)]
struct CbvBindings {
    head: usize,
    tail: usize,
    count: u32,
}
impl CbvBindings {
    const fn new() -> Self {
        Self {
            head: 0,
            tail: 0,
            count: 0,
        }
    }
    fn append(&mut self, node: usize) {
        assert!(node != 0 && self.count < u32::MAX);
        unsafe {
            (*(node as *mut CbvBindingNode)).next = 0;
        }
        if self.tail == 0 {
            self.head = node;
        } else {
            unsafe {
                (*(self.tail as *mut CbvBindingNode)).next = node;
            }
        }
        self.tail = node;
        self.count += 1;
    }
    fn find(&self, parameter: u32) -> Option<&CbvBindingNode> {
        let mut next = self.head;
        for _ in 0..self.count {
            let node = unsafe { &*(next as *const CbvBindingNode) };
            if node.work.parameter == parameter {
                return Some(node);
            }
            next = node.next;
        }
        None
    }
}
fn release_cbv_bindings(bindings: CbvBindings) {
    let mut next = bindings.head;
    for _ in 0..bindings.count {
        assert!(next != 0);
        let pointer = next as *mut CbvBindingNode;
        let node = unsafe { pointer.read() };
        next = node.next;
        if let Some(range) = node.range {
            native_resources::release_buffer_range(range);
        }
        if let Some(slot) = node.sampled_slot { native_descriptors::release_sampled_slot(slot); }
        if let Some(root)=node.static_root{native_shaders::release_empty_root_binding(root);}
        if let Some(slot) = node.slot {
            native_descriptors::release_shader_slot(slot);
        }
        if let Some(key) = node.table {
            native_descriptors::release_shader_heap(key.heap);
        }
        unsafe {
            ql_dx12_native_recording_free(pointer.cast());
        }
    }
    assert!(next == 0);
}
fn retain_cbv_binding(
    device: usize,
    cookie: u64,
    parameter: u32,
    word_offset: u32,
    kind: u32,
    address: u64,
    required_bytes: u32,
) -> Result<usize, i32> {
    if !matches!(kind, 2 | 3 | 4 | 11 | 13)
        || address % (if kind == 2 { 256 } else { 4 }) != 0
        || (address == 0 && required_bytes == 0)
    {
        return Err(INVALID);
    }
    let range = if address == 0 {
        None
    } else {
        Some(native_resources::retain_buffer_tail(
            device, cookie, address, if matches!(kind,11|13) { u64::MAX } else { 65536 },
        )?)
    };
    if matches!(kind,4|13)
        && range
            .as_ref()
            .is_none_or(|range| range.kind != crate::resources::DEFAULT)
    {
        if let Some(range) = range {
            native_resources::release_buffer_range(range);
        }
        return Err(INVALID);
    }
    let bytes = range.as_ref().map_or(65536, |range| range.bytes);
    if u64::from(required_bytes) > bytes && !(matches!(kind,11|13) && required_bytes == 4) {
        if let Some(range) = range {
            native_resources::release_buffer_range(range);
        }
        return Err(NO_INTERFACE);
    }
    let memory =
        unsafe { ql_dx12_native_recording_allocate(core::mem::size_of::<CbvBindingNode>()) }
            as *mut CbvBindingNode;
    if memory.is_null() {
        if let Some(range) = range {
            native_resources::release_buffer_range(range);
        }
        return Err(NO_MEMORY);
    }
    // A consumed null descriptor owns no fabricated native resource or GPUVA.
    // Its retained PSO/root owns the real immutable zero-filled Vulkan backing.
    let work = CbvWork {
        view_owner: 0,
        buffer_token: range.as_ref().map_or(0, |range| range.token),
        offset: range.as_ref().map_or(0, |range| range.offset),
        bytes,
        parameter,
        word_offset,
        required_bytes,
        kind,
        format:0,
        mapping:0,
    };
    unsafe {
        memory.write(CbvBindingNode {
            next: 0,
            work,
            range,
            table: None,
            slot: None,
            sampled_slot: None,
            static_root:None,
            counter_fault:CounterFaultIdentity::default(),
        });
    }
    Ok(memory as usize)
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_cbv_work(node: usize, output: *mut CbvWork) -> usize {
    let node = unsafe { &*(node as *const CbvBindingNode) };
    unsafe {
        output.write(node.work);
    }
    node.next
}
struct CbvSnapshots {
    projection:crate::native_shaders::root_projection::Mapping,
    mixed_arrays:u64,
    counters:u64,
    srv_layouts:crate::native_shaders::SrvLayoutSet,
    static_root:Option<(usize,u64)>,
    array_counts:[u16;64],
    buffer_strides: [u16; 64],
    buffer_formats: [u16;64],
    image_shapes:[u16;64],
    comparison_samplers:u64,
    sampler_elements:crate::shader_native_contract::NativeSamplerModes,
    states: usize,
    heaps: [Option<native_descriptors::ShaderHeapIdentity>; 2],
    image_states:usize,
    public_image_states:bool,
    tables: [u64; 64],
    table_offsets: [u32; 64],
    table_states: [u32; 64],
    kinds: [u32; 64],
    addresses: [u64; 64],
    root_addresses:[u64;64],
    offsets: [u32; 64],
    required: [u32; 64],
}
fn srv_state(buffers: &crate::native_shaders::BufferRequirements, i: usize) -> u32 {
    let mut state = 0;
    if buffers.pixel_reads & (1u64 << i) != 0 {
        state |= native_resources::PIXEL_SHADER_RESOURCE;
    }
    if buffers.non_pixel_reads & (1u64 << i) != 0 {
        state |= native_resources::NON_PIXEL_SHADER_RESOURCE;
    }
    state
}
fn binding_plan<'a>(root:&'a crate::native_shaders::EmptyRootBindingLease,buffers:&'a crate::native_shaders::BufferRequirements)->&'a crate::native_shaders::RootPlan{buffers.projection.plan().unwrap_or(root.plan())}
fn snapshot_root_constants(list:&List,buffers:&crate::native_shaders::BufferRequirements)->Result<RootConstants,i32>{
    let root=list.root.as_ref().ok_or(INVALID)?;let plan=binding_plan(root,buffers);
    Ok(RootConstants{words:plan.words,values:buffers.projection.values(root.plan(),list.root_values)?,..RootConstants::default()})
}
fn snapshot_cbvs(list: &List, buffers: &crate::native_shaders::BufferRequirements) -> Result<CbvSnapshots, i32> {
    let plan = binding_plan(list.root.as_ref().ok_or(INVALID)?,buffers);
    let mut required = buffers.bytes;
    for (i, bytes) in required.iter_mut().enumerate() { if (buffers.sampled_images | buffers.samplers | buffers.storage_images) & (1u64 << i) != 0 { *bytes = 1; } }
    let mut snapshot = CbvSnapshots {
        projection:buffers.projection,
        mixed_arrays:buffers.sampled_images&buffers.storage_srvs,
        counters:buffers.counter_bindings,
        srv_layouts:buffers.srv_layouts,
        static_root:Some(list.root.as_ref().unwrap().caller_identity()),
        array_counts:plan.range_counts,
        buffer_strides: buffers.strides,
        buffer_formats: buffers.formats,
        image_shapes:buffers.image_shapes,
        comparison_samplers:buffers.comparison_samplers,
        sampler_elements:buffers.sampler_elements,
        states: list.buffer_states.tail,
        heaps: if buffers.projection.active(){[list.shader_heaps[0].as_ref().map(|h|h.identity()),list.shader_heaps[1].as_ref().map(|h|h.identity())]}else{[None;2]},
        image_states: list.sampled_states.tail,
        public_image_states: list.runtime_error!=0,
        tables: if buffers.projection.active(){list.table_handles}else{[0;64]},
        table_offsets: [0; 64],
        table_states: [0; 64],
        kinds: [0; 64],
        addresses: [0; 64],
        root_addresses:[0;64],
        offsets: [0; 64],
        required,
    };
    for (index, bytes) in required.iter().enumerate() {
        if *bytes == 0 {
            continue;
        }
        if index >= plan.count as usize || !matches!(plan.parameters[index].kind, 2..=13) {
            return Err(INVALID);
        }
        snapshot.offsets[index] = plan.parameters[index].offset;
        if plan.parameters[index].kind==11 {if buffers.samplers&(1u64<<index)==0{return Err(INVALID);}snapshot.kinds[index]=15;continue;}
        snapshot.kinds[index] = if plan.parameters[index].kind==12{17}else if plan.parameters[index].kind==10{8}else{plan.parameters[index].kind};
        if buffers.sampled_images & (1u64 << index) != 0 { snapshot.kinds[index] = 9; snapshot.offsets[index] = index as u32; }
        if buffers.root_uniforms & (1u64 << index) != 0 && plan.parameters[index].kind!=12 { snapshot.kinds[index] = 10; }
        if buffers.storage_srvs & (1u64 << index) != 0 { snapshot.kinds[index] = if matches!(snapshot.kinds[index],6|9) { 11 } else { 12 }; }
        if buffers.storage_uavs & (1u64 << index) != 0 { snapshot.kinds[index] = if snapshot.kinds[index]==13{21}else if snapshot.kinds[index] == 7 { 13 } else { 14 }; }
        if buffers.storage_images&(1u64<<index)!=0{snapshot.kinds[index]=18;snapshot.offsets[index]=index as u32;}
        if matches!(snapshot.kinds[index], 5..=9 | 11 | 13 |17|18|21) {
            if buffers.projection.active(){
                snapshot.table_states[index]=match snapshot.kinds[index]{5|17=>native_resources::VERTEX_BUFFER,7|13|18|21=>native_resources::UNORDERED_ACCESS,_=>srv_state(buffers,index)};
                if matches!(snapshot.kinds[index],11|17){
                    for origin in buffers.projection.origins().iter().filter(|o|o.binding as usize==index){
                        let source=buffers.projection.source(index,origin.first)?;if !matches!(source.kind,2|3){continue;}if source.root>=64{return Err(INVALID);}
                        if let Some(node)=list.cbv_bindings.find(source.root){
                            let range=node.range.as_ref().ok_or(INVALID)?;let needed=if source.kind==2{native_resources::VERTEX_BUFFER}else{srv_state(buffers,index)};
                            let state=buffer_use_state_for(list,range.resource,range.resource_cookie,needed).unwrap_or(range.initial);
                            if node.work.kind!=source.kind || !native_resources::buffer_state_allows(range.kind,state,needed){return Err(INVALID);}
                            snapshot.root_addresses[source.root as usize]=range.address;
                        }
                    }
                }
                continue;
            }
            let heap_type = usize::from(snapshot.kinds[index] == 8);
            let heap = list.shader_heaps[heap_type].as_ref().ok_or(INVALID)?;
            let handle = list.table_handles[usize::from(plan.table_parameter[index])];
            let offset = plan.parameters[index].words;
            if handle == 0 || !unsafe { heap.contains_locked(handle, offset) } {
                return Err(INVALID);
            }
            snapshot.heaps[heap_type] = Some(heap.identity());
            snapshot.tables[index] = handle;
            snapshot.table_offsets[index] = offset;
            snapshot.table_states[index] = match snapshot.kinds[index] {
                5 |17 => native_resources::VERTEX_BUFFER,
                7 | 13 |18|21=> native_resources::UNORDERED_ACCESS,
                _ => srv_state(buffers, index),
            };
            continue;
        }
        let logical=if buffers.projection.active(){buffers.projection.source(index,0)?.root}else{index as u32};
        let Some(node) = list.cbv_bindings.find(logical) else {
            if matches!(snapshot.kinds[index],4|14) {
                return Err(INVALID);
            }
            continue;
        };
        let range = node.range.as_ref().ok_or(INVALID)?;
        let needed = if matches!(snapshot.kinds[index],4|14) {
            native_resources::UNORDERED_ACCESS
        } else if matches!(snapshot.kinds[index], 2 | 10) {
            native_resources::VERTEX_BUFFER
        } else {
            srv_state(buffers, index)
        };
        let state=buffer_use_state_for(list,range.resource,range.resource_cookie,needed).unwrap_or(range.initial);
        if node.work.kind != (if snapshot.kinds[index] == 10 { 2 } else if snapshot.kinds[index] == 12 { 3 } else if snapshot.kinds[index] == 14 { 4 } else { snapshot.kinds[index] })
            || !native_resources::buffer_state_allows(range.kind, state, needed)
            || (matches!(snapshot.kinds[index],4|14) && range.kind != crate::resources::DEFAULT)
        {
            return Err(INVALID);
        }
        if u64::from(*bytes) > range.bytes && !(matches!(snapshot.kinds[index],12|14) && *bytes == 4) {
            return Err(NO_INTERFACE);
        }
        snapshot.addresses[index] = range.address;
    }
    Ok(snapshot)
}
fn retain_static_sampler(device:usize,cookie:u64,storage:usize,root_cookie:u64,source:u32,parameter:u32,comparison:bool)->Result<usize,i32>{
 let root=native_shaders::retain_empty_root_binding(device,cookie,storage,root_cookie)?;
 let (owner,metadata)=match root.static_sampler(source as usize,comparison){Ok(owner)=>owner,Err(e)=>{native_shaders::release_empty_root_binding(root);return Err(e);}};
 let memory=unsafe{ql_dx12_native_recording_allocate(core::mem::size_of::<CbvBindingNode>())} as *mut CbvBindingNode;
 if memory.is_null(){native_shaders::release_empty_root_binding(root);return Err(NO_MEMORY);}
 unsafe{memory.write(CbvBindingNode{next:0,work:CbvWork{parameter,word_offset:parameter,required_bytes:1,kind:8,view_owner:owner,bytes:metadata,..CbvWork::default()},range:None,table:None,slot:None,sampled_slot:None,static_root:Some(root),counter_fault:CounterFaultIdentity::default()})};Ok(memory as usize)
}
// Unconsumed image elements use Vulkan null descriptors, just as explicit
// null image SRVs do. They have no caller heap slot or backing to retain.
fn retain_unused_image(parameter:u32,element:u32,storage:bool)->Result<usize,i32>{
    let memory=unsafe{ql_dx12_native_recording_allocate(core::mem::size_of::<CbvBindingNode>())} as *mut CbvBindingNode;
    if memory.is_null(){return Err(NO_MEMORY);}
    unsafe{memory.write(CbvBindingNode{next:0,work:CbvWork{parameter,word_offset:parameter,required_bytes:1,kind:if storage{17}else{6},offset:u64::from(element),..CbvWork::default()},range:None,table:None,slot:None,sampled_slot:None,static_root:None,counter_fault:CounterFaultIdentity::default()})};Ok(memory as usize)
}
fn retain_unused_uav(parameter:u32,element:u32,access:u16)->Result<usize,i32>{
    let memory=unsafe{ql_dx12_native_recording_allocate(core::mem::size_of::<CbvBindingNode>())} as *mut CbvBindingNode;
    if memory.is_null(){return Err(NO_MEMORY);}
    unsafe{memory.write(CbvBindingNode{next:0,work:CbvWork{parameter,word_offset:parameter,required_bytes:4,kind:21,view_owner:element as usize,bytes:65536,mapping:u32::from(access&0x0700),..CbvWork::default()},range:None,table:None,slot:None,sampled_slot:None,static_root:None,counter_fault:CounterFaultIdentity::default()})};Ok(memory as usize)
}
fn retain_unused_counter(device:usize,cookie:u64,parameter:u32,element:u32)->Result<usize,i32>{
    let memory=unsafe{ql_dx12_native_recording_allocate(core::mem::size_of::<CbvBindingNode>())} as *mut CbvBindingNode;
    if memory.is_null(){return Err(NO_MEMORY);}
    unsafe{memory.write(CbvBindingNode{next:0,work:CbvWork{parameter,word_offset:parameter,required_bytes:4,kind:23,view_owner:element as usize,bytes:8,..CbvWork::default()},range:None,table:None,slot:None,sampled_slot:None,static_root:None,counter_fault:CounterFaultIdentity{device,cookie}});(*memory).work.buffer_token=&(*memory).counter_fault as *const CounterFaultIdentity as usize as u64;};Ok(memory as usize)
}
fn retain_uav_table_snapshot(device:usize,cookie:u64,snapshot:&CbvSnapshots,i:usize,bindings:&mut CbvBindings)->Result<(),i32>{
    let typed=snapshot.srv_layouts.contains_binding(i+64);
    let raw=snapshot.srv_layouts.contains_binding(i);
    let identity=snapshot.heaps[0].ok_or(INVALID)?;
    let source=|element:u32|->Result<(u64,u32),i32>{if snapshot.projection.active(){let source=snapshot.projection.source(i,element)?;if source.kind!=7 || source.root>=64{return Err(INVALID);}
        Ok((snapshot.tables[source.root as usize],source.offset))}else{Ok((snapshot.tables[i],snapshot.table_offsets[i].checked_add(element).ok_or(INVALID)?))}};
    for plane in 0..2{if (plane==0 && !raw)||(plane==1 && !typed){continue;}
        let parameter=(i+plane*64) as u32;
        for element in 0..u32::from(snapshot.array_counts[i].max(1)){
            let layout=snapshot.srv_layouts.get(parameter as usize,element);
            let node=if let Some(layout)=layout{
                let (handle,offset)=source(element)?;if handle==0{return Err(INVALID);}
                let node=retain_table_binding(identity,parameter,parameter,handle,offset,if snapshot.array_counts[i]!=0{21}else{13},layout.states,layout.stride,layout.format,0,layout.flags,None,snapshot.required[i],snapshot.states,snapshot.image_states,snapshot.public_image_states)?;
                unsafe{let node=&mut *(node as *mut CbvBindingNode);node.work.view_owner=element as usize;if let Some(key)=node.table.as_mut(){key.array_element=element;}}node
            }else{retain_unused_uav(parameter,element,0)?};
            bindings.append(node);
        }
    }
    if snapshot.counters&(1u64<<i)!=0{
        for element in 0..u32::from(snapshot.array_counts[i].max(1)){
            let layout=snapshot.srv_layouts.get(i,element);
            let node=if let Some(layout)=layout.filter(|r|r.stride!=0){
                let (handle,offset)=source(element)?;let node=retain_table_binding(identity,128+i as u32,128+i as u32,handle,offset,20,native_resources::UNORDERED_ACCESS,layout.stride,0,0,0,None,4,snapshot.states,snapshot.image_states,snapshot.public_image_states)?;
                if snapshot.array_counts[i]!=0{unsafe{let n=&mut *(node as *mut CbvBindingNode);n.work.kind=22;n.work.view_owner=element as usize;if let Some(key)=n.table.as_mut(){key.array_element=element;}}}node
            }else{retain_unused_counter(device,cookie,128+i as u32,element)?};bindings.append(node);
        }
    }
    Ok(())
}
fn retain_cbv_snapshots(device:usize,cookie:u64,snapshot:CbvSnapshots)->Result<CbvBindings,i32>{
    let mut bindings=CbvBindings::new();
    for i in 0..64 {
        if snapshot.required[i]==0{continue;}
        if matches!(snapshot.kinds[i],13|21) && (snapshot.srv_layouts.contains_binding(i+64) || snapshot.srv_layouts.contains_binding(i)){
            if let Err(e)=retain_uav_table_snapshot(device,cookie,&snapshot,i,&mut bindings){release_cbv_bindings(bindings);return Err(e);}continue;
        }
        let mixed=snapshot.kinds[i]!=18 && snapshot.mixed_arrays&(1u64<<i)!=0;
        let texel_array=snapshot.srv_layouts.contains_binding(i+192);
        for plane in 0..if texel_array{3}else if mixed{2}else{1}{
            if texel_array && ((plane==0 && !mixed) || (plane==1 && !snapshot.srv_layouts.contains_binding(i+if mixed{64}else{0}))){continue;}
            let kind=if texel_array{if plane==0{9}else{11}}else if mixed{if plane==0{9}else{11}}else{snapshot.kinds[i]};
            let typed=texel_array && plane==2 || (!texel_array && kind==11 && snapshot.array_counts[i]==0 && snapshot.buffer_formats[i]!=0);
            let parameter=i+if typed{192}else if kind==11 && snapshot.srv_layouts.contains_binding(i+64){64}else{0};
            let buffer_array=matches!(kind,11|21) && snapshot.array_counts[i]!=0;
            let image_array=matches!(kind,9|18) && snapshot.array_counts[i]!=0 && snapshot.srv_layouts.contains_binding(i);
            let required=if mixed && kind==9{1}else{snapshot.required[i]};
            for element in 0..u32::from(snapshot.array_counts[i].max(1)){
                let layout=if buffer_array || image_array || kind==18{snapshot.srv_layouts.get(parameter,element)}else{None};
                let candidate=if kind==17 && snapshot.projection.active() && !snapshot.projection.origins().iter().any(|o|o.binding as usize==i && element>=o.first && element-o.first<o.count){
                    let node=retain_cbv_binding(device,cookie,parameter as u32,parameter as u32,2,0,1);
                    if let Ok(node)=node{unsafe{let work=&mut (*(node as *mut CbvBindingNode)).work;work.kind=16;work.bytes=0;work.view_owner=element as usize;}}
                    node
                }else if kind==17 && snapshot.projection.active() && snapshot.projection.source(i,element).is_ok_and(|s|s.kind==2){
                    (||{let source=snapshot.projection.source(i,element)?;let address=*snapshot.root_addresses.get(source.root as usize).ok_or(INVALID)?;
                        let node=retain_cbv_binding(device,cookie,parameter as u32,parameter as u32,2,address,1)?;
                        unsafe{let work=&mut (*(node as *mut CbvBindingNode)).work;work.kind=24;work.view_owner=element as usize;}Ok(node)
                    })()
                }else if kind==11 && buffer_array && layout.is_some() && snapshot.projection.active() && snapshot.projection.source(i,element).is_ok_and(|s|s.kind==3){
                    (||{let source=snapshot.projection.source(i,element)?;let address=*snapshot.root_addresses.get(source.root as usize).ok_or(INVALID)?;
                        retain_cbv_binding(device,cookie,parameter as u32,parameter as u32,11,address,required)
                    })()
                }else if kind==11 && buffer_array && layout.is_none(){
                    retain_cbv_binding(device,cookie,parameter as u32,if typed{parameter as u32}else{snapshot.offsets[i]},11,0,4)
                }else if image_array && layout.is_none(){
                    retain_unused_image(parameter as u32,element,kind==18)
                }else if kind==15{
                    (||{let source=if snapshot.projection.active(){snapshot.projection.source(i,0)?.entry}else{parameter as u32};snapshot.static_root.map_or(Err(INVALID),|(storage,root_cookie)|retain_static_sampler(device,cookie,storage,root_cookie,source,parameter as u32,snapshot.comparison_samplers&(1u64<<i)!=0))})()
                }else if matches!(kind,5..=9|11|13|17|18|21){
                    (||{let (handle,offset)=if snapshot.projection.active(){let source=snapshot.projection.source(i,element)?;if !matches!(source.kind,5..=8) || source.root>=64{return Err(INVALID);}(snapshot.tables[source.root as usize],source.offset)}else{(snapshot.tables[i],snapshot.table_offsets[i].checked_add(element).ok_or(INVALID)?)};if handle==0{return Err(INVALID);}snapshot.heaps[usize::from(kind==8)].map_or(Err(INVALID),|identity|retain_table_binding(identity,parameter as u32,if typed{parameter as u32}else{snapshot.offsets[i]},handle,offset,kind,layout.map_or(snapshot.table_states[i],|r|r.states),layout.map_or(snapshot.buffer_strides[i],|r|r.stride),layout.map_or(snapshot.buffer_formats[i],|r|r.format),layout.filter(|r|r.image_shape!=0).map_or(snapshot.image_shapes[i],|r|r.image_shape),if kind==18{layout.map_or(0,|r|r.flags)}else{0},snapshot.sampler_elements.mode(i,element),required,snapshot.states,snapshot.image_states,snapshot.public_image_states))})()
                }else{
                    retain_cbv_binding(device,cookie,parameter as u32,snapshot.offsets[i],if kind==10{2}else if kind==12{11}else if kind==14{13}else{kind},snapshot.addresses[i],required)
                };
                match candidate {
                    Ok(node)=>{
                        if matches!(kind,8|9|17|18){unsafe{let node=&mut *(node as *mut CbvBindingNode);if kind!=17{node.work.offset=u64::from(element);}if let Some(table)=node.table.as_mut(){table.array_element=element;}}}
                        if buffer_array{unsafe{let node=&mut *(node as *mut CbvBindingNode);node.work.kind=if kind==21{21}else{19};node.work.view_owner=element as usize;if let Some(table)=node.table.as_mut(){table.array_element=element;}}}
                        if kind==10{unsafe{(*(node as *mut CbvBindingNode)).work.kind=10;}}
                        bindings.append(node);
                        if snapshot.counters&(1u64<<i)!=0 {
                            if kind!=13 && kind!=21 {release_cbv_bindings(bindings);return Err(INVALID);}
                            let key=unsafe{&*(node as *const CbvBindingNode)}.table.as_ref().ok_or(INVALID);
                            let counter=(||{let key=key?;let identity=snapshot.heaps[0].ok_or(INVALID)?;
                                retain_table_binding(identity,128+i as u32,128+i as u32,key.handle,key.offset,20,native_resources::UNORDERED_ACCESS,key.shader_stride,0,0,0,None,4,snapshot.states,snapshot.image_states,snapshot.public_image_states)})();
                            match counter{Ok(counter)=>{if kind==21{unsafe{let c=&mut *(counter as *mut CbvBindingNode);c.work.kind=22;c.work.view_owner=element as usize;if let Some(key)=c.table.as_mut(){key.array_element=element;}}}bindings.append(counter)},Err(status)=>{release_cbv_bindings(bindings);return Err(status);}}
                        }
                    },
                    Err(e)=>{release_cbv_bindings(bindings);return Err(e);}
                }
            }
        }
    }
    Ok(bindings)
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RootConstants {
    pub words: u32,
    pub values: [u32; 64],
    pub cbv_head: u64,
    pub cbv_count: u32,
    pub cbv_reserved: u32,
}
impl Default for RootConstants {
    fn default() -> Self {
        Self {
            words: 0,
            values: [0; 64],
            cbv_head: 0,
            cbv_count: 0,
            cbv_reserved: 0,
        }
    }
}

/// Internal scalar query payload; it never changes a frozen callback record.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct QueryWork {
    pub owner: u64,
    pub heap_kind: u32,
    pub heap_count: u32,
    pub index: u32,
    pub count: u32,
    pub data_kind: u32,
    pub reserved: u32,
    pub buffer: u64,
    pub offset: u64,
    pub bytes: u64,
}
pub fn visit_query_work(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields{($($name:ident:$kind:ident),*)=>{$(field(stringify!($name),stringify!($kind),core::mem::offset_of!(QueryWork,$name));)*};}
    fields!(owner:u64,heap_kind:u32,heap_count:u32,index:u32,count:u32,data_kind:u32,reserved:u32,buffer:u64,offset:u64,bytes:u64);
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct QueryKey {
    owner: usize,
    index: u32,
    kind: u32,
    data_kind:u32,
}
pub const QUERY_TIMESTAMP: u32 = 2;
pub const QUERY_BEGIN: u32 = 3;
pub const QUERY_END: u32 = 4;
pub const QUERY_RESOLVE: u32 = 5;
pub const INDIRECT_DRAW: u32 = 6;
pub const INDIRECT_INDEXED_DRAW:u32=7;
pub const BUFFER_UAV_CLEAR: u32 = 8;
pub const IMAGE_UAV_CLEAR:u32=9;
pub const COMPUTE_DISPATCH:u32=10;
pub const BUFFER_COPY: u32 = 11;
pub const ATTACHMENT_CLEAR:u32=12;
pub const TEXTURE_TRANSFER:u32=13;
pub const IMAGE_COPY:u32=14;
pub const IMAGE_RESOLVE:u32=15;
pub const IMAGE_REGION_COPY:u32=16;
pub const MEMORY_BARRIER:u32=17;
pub const PREDICATE_SET:u32=18;
pub const IMAGE_BLIT:u32=19;
pub const HISTORY_MARKER:u32=20;
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct BufferCopyWork {
    pub source: u64,
    pub destination: u64,
    pub source_offset: u64,
    pub destination_offset: u64,
    pub bytes: u64,
    pub destination_kind: u32,
    pub reserved: u32,
}
pub fn visit_buffer_copy_work(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields{($($name:ident:$kind:ident),*)=>{$(field(stringify!($name),stringify!($kind),core::mem::offset_of!(BufferCopyWork,$name));)*};}
    fields!(source:u64,destination:u64,source_offset:u64,destination_offset:u64,bytes:u64,destination_kind:u32,reserved:u32);
}
#[repr(C)]
#[derive(Clone,Copy,Default)]
pub struct ImageClearWork {pub owner:u64,pub r:u32,pub g:u32,pub b:u32,pub a:u32,pub float_clear:u32,pub reserved:u32}
pub fn visit_image_clear_work(mut field:impl FnMut(&str,&str,usize)){
    macro_rules! fields{($($name:ident:$kind:ident),*)=>{$(field(stringify!($name),stringify!($kind),core::mem::offset_of!(ImageClearWork,$name));)*};}
    fields!(owner:u64,r:u32,g:u32,b:u32,a:u32,float_clear:u32,reserved:u32);
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct BufferFillWork {
    pub buffer: u64,
    pub offset: u64,
    pub bytes: u64,
    pub value: u32,
    /// Zero retains the scalar DWORD fill; 1/2/8/16 is a typed byte pattern.
    pub reserved: u32,
    pub value_y:u32,
    pub value_z:u32,
    pub value_w:u32,
}
pub fn visit_buffer_fill_work(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields{($($name:ident:$kind:ident),*)=>{$(field(stringify!($name),stringify!($kind),core::mem::offset_of!(BufferFillWork,$name));)*};}
    fields!(buffer:u64,offset:u64,bytes:u64,value:u32,reserved:u32,value_y:u32,value_z:u32,value_w:u32);
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct IndirectWork {
    pub buffer_token: u64,
    pub offset: u64,
    pub bytes: u64,
    pub count: u32,
    pub stride: u32,
    pub reserved: u32,
    pub reserved1: u32,
}
pub fn visit_indirect_work(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields{($($name:ident:$kind:ident),*)=>{$(field(stringify!($name),stringify!($kind),core::mem::offset_of!(IndirectWork,$name));)*};}
    fields!(buffer_token:u64,offset:u64,bytes:u64,count:u32,stride:u32,reserved:u32,reserved1:u32);
}
#[derive(Clone, Copy)]
struct IndirectRequest {
    signature: usize,
    signature_cookie: u64,
    buffer: usize,
    buffer_cookie: u64,
    offset: u64,
    count: u32,
    count_buffer: usize,
    count_cookie: u64,
    count_offset: u64,
}
struct IndirectRecording {
    signature: crate::native_signatures::SignatureLease,
    arguments: native_resources::IndirectReadLease,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct GraphicsWork {
    pub predicate:u64,
    pub pipeline: u64,
    pub target: u64,
    pub depth_target: u64,
    pub buffer: u64,
    pub kind: u32,
    pub reserved: u32,
    pub state: DirectState,
    pub raster: RasterArrays,
    pub arguments: DrawArguments,
    pub indexed: IndexedWork,
    pub constants: BlendConstants,
    pub root_constants: RootConstants,
    pub so_mask:u32,
    pub so_reserved:u32,
    pub stream_output:[StreamOutputWork;4],
    pub vertex_head: u64,
    pub vertex_count: u32,
    pub vertex_reserved: u32,
    pub target_count: u32,
    pub target_reserved: u32,
    pub targets_tail: [u64; 7],
    pub topology: u32,
    pub topology_reserved: u32,
    pub query: QueryWork,
    pub indirect: IndirectWork,
    pub fill: BufferFillWork,
    pub image_clear:ImageClearWork,
    pub dispatch:DispatchArguments,
    pub copy:BufferCopyWork,
    pub attachment_clear:RenderTargetWork,
    pub texture:TextureTransferWork,
    pub image_copy:ImageCopyWork,
    pub image_resolve:ImageResolveWork,pub image_region:ImageRegionWork,
    pub image_blit:ImageBlitWork,
}
#[repr(C)]
#[derive(Clone,Copy,Default)]
pub struct TextureTransferWork {
    pub image: u64,
    pub buffer: u64,
    pub upload: u32,
    pub region: u32,
    pub footprint: ImageReadbackFootprint,
}
pub fn visit_texture_transfer_work(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields{($($n:ident:$t:ident),*)=>{$(field(stringify!($n),stringify!($t),core::mem::offset_of!(TextureTransferWork,$n));)*};}
    fields!(image:u64,buffer:u64,upload:u32,region:u32,footprint:ImageReadbackFootprint);
}
#[repr(C)]
#[derive(Clone,Copy,Default)]
pub struct ImageCopyWork {
    pub source: u64,
    pub destination: u64,
}
pub fn visit_image_copy_work(mut field: impl FnMut(&str, &str, usize)) {
    field(
        "source",
        "u64",
        core::mem::offset_of!(ImageCopyWork, source),
    );
    field(
        "destination",
        "u64",
        core::mem::offset_of!(ImageCopyWork, destination),
    );
}
#[repr(C)]
#[derive(Clone,Copy,Default)]
pub struct ImageResolveWork{pub source:u64,pub destination:u64,pub source_subresource:u32,pub destination_subresource:u32}
pub fn visit_image_resolve_work(mut field:impl FnMut(&str,&str,usize)){
    macro_rules! fields{($($n:ident:$t:ident),*)=>{$(field(stringify!($n),stringify!($t),core::mem::offset_of!(ImageResolveWork,$n));)*};}
    fields!(source:u64,destination:u64,source_subresource:u32,destination_subresource:u32);
}
// Paired internal work record;the original WDK and shader compiler ABIs stay unchanged.
#[repr(C)]
#[derive(Clone,Copy,Default)]
pub struct ImageBlitInput {
    pub source_subresource:u64,pub destination_subresource:u64,
    pub source_left:u32,pub source_top:u32,pub source_right:u32,pub source_bottom:u32,
    pub destination_left:u32,pub destination_top:u32,pub destination_right:u32,pub destination_bottom:u32,
    pub flags:u32,pub rotation:u32,
    pub clip_left:u32,pub clip_top:u32,pub clip_right:u32,pub clip_bottom:u32,
}
pub fn visit_image_blit_input(mut field:impl FnMut(&str,&str,usize)){
    macro_rules! fields{($($n:ident:$t:ident),*)=>{$(field(stringify!($n),stringify!($t),core::mem::offset_of!(ImageBlitInput,$n));)*};}
    fields!(source_subresource:u64,destination_subresource:u64,source_left:u32,source_top:u32,source_right:u32,source_bottom:u32,destination_left:u32,destination_top:u32,destination_right:u32,destination_bottom:u32,flags:u32,rotation:u32,clip_left:u32,clip_top:u32,clip_right:u32,clip_bottom:u32);
}
#[repr(C)]
#[derive(Clone,Copy,Default)]
pub struct ImageBlitWork{pub source:u64,pub destination:u64,pub input:ImageBlitInput}
pub fn visit_image_blit_work(mut field:impl FnMut(&str,&str,usize)){
    field("source","u64",core::mem::offset_of!(ImageBlitWork,source));field("destination","u64",core::mem::offset_of!(ImageBlitWork,destination));field("input","ImageBlitInput",core::mem::offset_of!(ImageBlitWork,input));
}
impl ImageBlitInput {
    fn valid_bounds(&self,src:(u32,u32,u32),dst:(u32,u32,u32))->bool {
        let clipped=self.clip_left|self.clip_top|self.clip_right|self.clip_bottom!=0;
        (!clipped || (self.clip_left<self.clip_right && self.clip_top<self.clip_bottom && self.clip_left>=self.destination_left && self.clip_top>=self.destination_top && self.clip_right<=self.destination_right && self.clip_bottom<=self.destination_bottom)) &&
        self.flags&!15==0 && self.rotation<=4 && src.2==1 && dst.2==1 &&
        self.source_left<self.source_right && self.source_top<self.source_bottom && self.source_right<=src.0 && self.source_bottom<=src.1 &&
        self.destination_left<self.destination_right && self.destination_top<self.destination_bottom && self.destination_right<=dst.0 && self.destination_bottom<=dst.1 &&
        (self.flags&4!=0 || if self.rotation==2 || self.rotation==4 {
            self.source_right-self.source_left==self.destination_bottom-self.destination_top && self.source_bottom-self.source_top==self.destination_right-self.destination_left
        }else{self.source_right-self.source_left==self.destination_right-self.destination_left && self.source_bottom-self.source_top==self.destination_bottom-self.destination_top})
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_image_blit_record(storage:usize,cookie:u64,source:usize,source_cookie:u64,destination:usize,destination_cookie:u64,input:*const ImageBlitInput)->i32 {
    if input.is_null(){return INVALID;}
    let value=unsafe{input.read()};
    record_image_blit(storage,cookie,source,source_cookie,destination,destination_cookie,value,value.flags&8!=0)
}
fn record_image_blit(storage:usize,cookie:u64,source:usize,source_cookie:u64,destination:usize,destination_cookie:u64,input:ImageBlitInput,present:bool)->i32 {
    if source==destination && input.source_subresource==input.destination_subresource{return INVALID;}
    let acquired=with_registry(|r|{let index=r.list(storage,cookie).ok_or(INVALID)?;let list=&mut r.lists[index];
        if list.operating{return Err(BUSY);}if !public_work_stream(list)||list.kind!=Kind::Direct||list.phase!=Phase::Recording{return Err(INVALID);}list.operating=true;Ok((index,list.device,list.device_cookie))});
    let(index,device,device_cookie)=match acquired{Ok(v)=>v,Err(e)=>return e};
    let src=match native_images::retain_recorded_image(device,device_cookie,source,source_cookie){Ok(v)=>v,Err(e)=>{binding_failed(index);return e;}};
    let dst=match native_images::retain_recorded_image(device,device_cookie,destination,destination_cookie){Ok(v)=>v,Err(e)=>{native_images::release_initialized_image(src);binding_failed(index);return e;}};
    let valid=(||{let a=src.subresource_extent(input.source_subresource).ok_or(INVALID)?;let b=dst.subresource_extent(input.destination_subresource).ok_or(INVALID)?;
        if !input.valid_bounds(a,b){return Err(INVALID);}
        let sf=native_images::formats::color_format(src.format()).ok_or(NO_INTERFACE)?;let df=native_images::formats::color_format(dst.format()).ok_or(NO_INTERFACE)?;
        if src.resource_type()!=native_images::IMAGE_RESOURCE_TEXTURE2D || dst.resource_type()!=native_images::IMAGE_RESOURCE_TEXTURE2D || sf.scalar!=3 || df.scalar!=3 || dst.sample_count()!=1{return Err(NO_INTERFACE);}
        if (src.sample_count()>1)!=(input.flags&1!=0) || (src.format()!=dst.format() && input.flags&2==0){return Err(INVALID);}
        native_objects::with_device_admission(device,device_cookie,||{let list=unsafe{&(*REGISTRY.0.get()).lists[index]};
            for(image,resource,generation,sub,copy_state)in[(&src,source,source_cookie,input.source_subresource,native_resources::COPY_SOURCE),(&dst,destination,destination_cookie,input.destination_subresource,native_resources::COPY_DEST)]{
                let required=if present{0}else{copy_state};
                let state=image_use_state_at(list,image,resource,generation,sub as u32,required);
                let allowed=if present{state==0 || (image.supports_state(copy_state) && state&copy_state==copy_state)}else{state==0 || state&copy_state==copy_state};
                if !image.supports_state(required)||!allowed{return Err(INVALID);}
            }Ok(())})
    })();
    if let Err(e)=valid{native_images::release_initialized_image(src);native_images::release_initialized_image(dst);binding_failed(index);return e;}
    let work=GraphicsWork{kind:IMAGE_BLIT,image_blit:ImageBlitWork{source:src.token(),destination:dst.token(),input},..GraphicsWork::default()};
    append_image_pair_work(index,device,device_cookie,src,dst,(destination,destination_cookie),input.destination_subresource as u32,if present{0}else{native_resources::COPY_DEST},work)
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ImageRegionInput {
    pub source_subresource: u64,
    pub destination_subresource: u64,
    pub x: u32,
    pub y: u32,
    pub z: u32,
    pub box_present: u32,
    pub physical_blocks:u32,
    pub left: u32,
    pub top: u32,
    pub front: u32,
    pub right: u32,
    pub bottom: u32,
    pub back: u32,
}
pub fn visit_image_region_copy(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields{($($n:ident:$t:ident),*)=>{$(field(stringify!($n),stringify!($t),core::mem::offset_of!(ImageRegionInput,$n));)*};}
    fields!(source_subresource:u64,destination_subresource:u64,x:u32,y:u32,z:u32,box_present:u32,physical_blocks:u32,left:u32,top:u32,front:u32,right:u32,bottom:u32,back:u32);
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ImageRegionWork {
    pub source: u64,
    pub destination: u64,
    pub region: ImageRegionInput,
}
pub fn visit_image_region_work(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields{($($n:ident:$t:ident),*)=>{$(field(stringify!($n),stringify!($t),core::mem::offset_of!(ImageRegionWork,$n));)*};}
    fields!(source:u64,destination:u64,region:ImageRegionInput);
}
impl ImageRegionInput {
    fn normalize(
        mut self,
        source: &ImageLease,
        destination: &ImageLease,
    ) -> Result<Option<Self>, i32> {
        let src = source
            .subresource_extent(self.source_subresource)
            .ok_or(INVALID)?;
        let dst = destination
            .subresource_extent(self.destination_subresource)
            .ok_or(INVALID)?;
        let depth=source.is_depth()||destination.is_depth();
        let geometry=if depth{(1,1,0)}else{native_images::formats::copy_geometry(source.format()).ok_or(INVALID)?};
        let (block_x,block_y,_)=geometry;
        let destination_geometry=if depth{(1,1,0)}else{native_images::formats::copy_geometry(destination.format()).ok_or(INVALID)?};
        let (destination_block_x,destination_block_y,_)=destination_geometry;
        if self.physical_blocks>1{return Err(INVALID);}
        if self.physical_blocks!=0 {
            self.x=self.x.checked_mul(destination_block_x).ok_or(INVALID)?;self.y=self.y.checked_mul(destination_block_y).ok_or(INVALID)?;
            if self.box_present!=0 {self.left=self.left.checked_mul(block_x).ok_or(INVALID)?;self.top=self.top.checked_mul(block_y).ok_or(INVALID)?;self.right=self.right.checked_mul(block_x).ok_or(INVALID)?;self.bottom=self.bottom.checked_mul(block_y).ok_or(INVALID)?;
                if self.right>src.0&&self.right==src.0.div_ceil(block_x)*block_x{self.right=src.0;}
                if self.bottom>src.1&&self.bottom==src.1.div_ceil(block_y)*block_y{self.bottom=src.1;}
            }
        }
        self.physical_blocks=0;
        if self.box_present > 1
            || !(source.copy_format_compatible(destination) || native_images::formats::reinterpret_copy_compatible(source.format(),destination.format()))
            || source.sample_count() != destination.sample_count()
            || source.sample_quality() != destination.sample_quality()
        {
            return Err(INVALID);
        }
        // Cross1D copies use the selected maintenance5 feature. Backend
        // preflight checks that actual device feature before any submission.
        let source_plane=native_images::image_subresource_parts(source.format(),source.mip_levels(),source.array_layers(),self.source_subresource).ok_or(INVALID)?.2;
        let destination_plane=native_images::image_subresource_parts(destination.format(),destination.mip_levels(),destination.array_layers(),self.destination_subresource).ok_or(INVALID)?.2;
        if source_plane!=destination_plane{return Err(INVALID);}
        if (depth || source.sample_count() > 1)
            && (self.box_present != 0 || self.x != 0 || self.y != 0 || self.z != 0 || src != dst)
        {
            return Err(INVALID);
        }
        if self.box_present == 0 {
            self.left = 0;
            self.top = 0;
            self.front = 0;
            self.right = src.0;
            self.bottom = src.1;
            self.back = src.2;
        }
        if self.left > self.right
            || self.top > self.bottom
            || self.front > self.back
            || self.right > src.0
            || self.bottom > src.1
            || self.back > src.2
        {
            return Err(INVALID);
        }
        let width = self.right - self.left;
        let height = self.bottom - self.top;
        let depth = self.back - self.front;
        let asymmetric=(block_x,block_y)!=(destination_block_x,destination_block_y);
        let destination_width=if asymmetric{width.div_ceil(block_x).checked_mul(destination_block_x).ok_or(INVALID)?}else{width};
        let destination_height=if asymmetric{height.div_ceil(block_y).checked_mul(destination_block_y).ok_or(INVALID)?}else{height};
        let destination_bound_x=if asymmetric{dst.0.div_ceil(destination_block_x)*destination_block_x}else{dst.0};
        let destination_bound_y=if asymmetric{dst.1.div_ceil(destination_block_y)*destination_block_y}else{dst.1};
        if self.x>dst.0 || self.y>dst.1 || self.x.checked_add(destination_width).is_none_or(|end| end > destination_bound_x)
            || self.y.checked_add(destination_height).is_none_or(|end| end > destination_bound_y)
            || self.z.checked_add(depth).is_none_or(|end| end > dst.2)
        {
            return Err(INVALID);
        }
        if width == 0 || height == 0 || depth == 0 {
            return Ok(None);
        }
        let (bw,bh,_) = geometry;
        if self.left%bw!=0 || self.top%bh!=0 || self.x%destination_block_x!=0 || self.y%destination_block_y!=0
            || (width%bw!=0 && (self.right!=src.0 || (!asymmetric && self.x+width!=dst.0)))
            || (height%bh!=0 && (self.bottom!=src.1 || (!asymmetric && self.y+height!=dst.1))) {return Err(INVALID);}
        self.box_present = 1;
        Ok(Some(self))
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_image_region_record(
    storage: usize,
    cookie: u64,
    source: usize,
    source_cookie: u64,
    destination: usize,
    destination_cookie: u64,
    region: *const ImageRegionInput,
) -> i32 {
    if region.is_null() {
        return INVALID;
    }
    let region = unsafe { region.read() };
    if source == destination && region.source_subresource == region.destination_subresource {
        return INVALID;
    }
    let acquired = with_registry(|r| {
        let index = r.list(storage, cookie).ok_or(INVALID)?;
        let list = &mut r.lists[index];
        if list.operating {
            return Err(BUSY);
        }
        if !public_work_stream(list)
            || list.phase != Phase::Recording
        {
            return Err(INVALID);
        }
        list.operating = true;
        Ok((index, list.device, list.device_cookie))
    });
    let (index, device, device_cookie) = match acquired {
        Ok(v) => v,
        Err(e) => return e,
    };
    let src =
        match native_images::retain_recorded_image(device, device_cookie, source, source_cookie)
        {
            Ok(v) => v,
            Err(e) => {
                binding_failed(index);
                return e;
            }
        };
    let dst = match native_images::retain_recorded_image(
        device,
        device_cookie,
        destination,
        destination_cookie,
    ) {
        Ok(v) => v,
        Err(e) => {
            native_images::release_initialized_image(src);
            binding_failed(index);
            return e;
        }
    };
    let normalized = region.normalize(&src, &dst);
    let region = match normalized {
        Ok(Some(v)) => v,
        other => {
            native_images::release_initialized_image(src);
            native_images::release_initialized_image(dst);
            binding_failed(index);
            return match other {
                Ok(None) => 0,
                Err(e) => e,
                _ => unreachable!(),
            };
        }
    };
    let state = native_objects::with_device_admission(device, device_cookie, || {
        let list = unsafe { &(*REGISTRY.0.get()).lists[index] };
        for (image, resource, generation, sub, required) in [
            (
                &src,
                source,
                source_cookie,
                region.source_subresource as u32,
                native_resources::COPY_SOURCE,
            ),
            (
                &dst,
                destination,
                destination_cookie,
                region.destination_subresource as u32,
                native_resources::COPY_DEST,
            ),
        ] {
            let current = image_use_state_at(list, image, resource, generation, sub, required);
            if !image.supports_state(required) || (current != 0 && current & required != required) {
                return Err(INVALID);
            }
        }
        Ok(())
    });
    if let Err(e) = state {
        native_images::release_initialized_image(src);
        native_images::release_initialized_image(dst);
        binding_failed(index);
        return e;
    }
    let work = GraphicsWork {
        kind: IMAGE_REGION_COPY,
        image_region: ImageRegionWork {
            source: src.token(),
            destination: dst.token(),
            region,
        },
        ..GraphicsWork::default()
    };
    append_image_pair_work(
        index,
        device,
        device_cookie,
        src,
        dst,
        (destination, destination_cookie),
        region.destination_subresource as u32,
        native_resources::COPY_DEST,
        work,
    )
}

pub fn visit_graphics_work(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields {($($name:ident:$kind:ident),*)=>{$(field(stringify!($name),stringify!($kind),core::mem::offset_of!(GraphicsWork,$name));)*};}
    fields!(predicate:u64,pipeline:u64,target:u64,depth_target:u64,buffer:u64,kind:u32,reserved:u32,state:DirectState,raster:RasterArrays,arguments:DrawArguments,indexed:IndexedWork,constants:BlendConstants,root_constants:RootConstants,so_mask:u32,so_reserved:u32,stream_output:StreamOutputArray,vertex_head:u64,vertex_count:u32,vertex_reserved:u32,target_count:u32,target_reserved:u32,targets_tail:TargetOwnerArray,topology:u32,topology_reserved:u32,query:QueryWork,indirect:IndirectWork,fill:BufferFillWork,image_clear:ImageClearWork,dispatch:DispatchArguments,copy:BufferCopyWork,attachment_clear:RenderTargetWork,texture:TextureTransferWork,image_copy:ImageCopyWork,image_resolve:ImageResolveWork,image_region:ImageRegionWork,image_blit:ImageBlitWork);
}
struct GraphicsRecording {
    next: usize,
    active_query_next: usize,
    pipeline: Option<PipelineBinding>,
    root: Option<EmptyRootBindingLease>,
    target: Option<RtvLease>,
    extra_targets: [Option<RtvLease>; 7],
    depth: Option<RtvLease>,
    index: Option<IndexBinding>,
    work: GraphicsWork,
    query: Option<crate::native_queries::QueryLease>,
    destination_write: Option<native_resources::BufferWriteLease>,
    image_clear:Option<native_descriptors::ImageClearLease>,
    copy:Option<CopyLease>,
    texture_upload:Option<native_resources::UploadLease>,
    copy_source_image:Option<ImageLease>,
    // Non-owning link into the same payload's owned image-state chain.
    image_state:usize,
    predicate_source:Option<native_resources::IndirectReadLease>,
    indirect: Option<IndirectRecording>,
    stream_output:[Option<StreamOutputCapture>;4],
    vertices: VertexBindings,
    cbvs: CbvBindings,
}
// Unique growable chain. Moving this value transfers all nodes; it is never
// cloned or copied. No large owner array is constructed on the Windows stack.
#[derive(Default)]
struct GraphicsStream {
    predicate:usize,
    head: usize,
    tail: usize,
    count: u32,
}
impl GraphicsStream {
    const fn new() -> Self {
        Self {
            predicate:0,
            head: 0,
            tail: 0,
            count: 0,
        }
    }
    fn append(&mut self, node: usize) {
        assert!(node != 0 && self.count < u32::MAX);
        let work=unsafe{&mut (*(node as *mut GraphicsRecording)).work};
        if work.kind==PREDICATE_SET{self.predicate=if work.copy.source==0{0}else{node};work.buffer=node as u64;}else if work.kind!=HISTORY_MARKER{work.predicate=self.predicate as u64;}
        if self.tail == 0 {
            self.head = node;
        } else {
            unsafe {
                (*(self.tail as *mut GraphicsRecording)).next = node;
            }
        }
        self.tail = node;
        self.count += 1;
    }
}
unsafe extern "C" {
    pub fn ql_dx12_native_recording_allocate(bytes: usize) -> *mut core::ffi::c_void;
    pub fn ql_dx12_native_recording_free(memory: *mut core::ffi::c_void);
    fn ql_dx12_native_graphics_submit(
        adapter: usize,
        pool: usize,
        head: usize,
        count: u32,
        result: *mut TransferResult,
    ) -> i32;
}
fn release_extra_targets(targets: [Option<RtvLease>; 7]) {
    for target in targets.into_iter().flatten() {
        native_descriptors::release_rtv(target);
    }
}
fn release_graphics_recording(command: GraphicsRecording) {
    if let Some(source)=command.predicate_source{native_resources::release_indirect_read(source);}
    if let Some(copy)=command.copy{native_resources::release_copy(copy);}
    if let Some(upload)=command.texture_upload{native_resources::release_upload(upload);}
    if let Some(image)=command.copy_source_image{native_images::release_initialized_image(image);}
    if let Some(indirect) = command.indirect {
        crate::native_signatures::release_signature(indirect.signature);
        native_resources::release_indirect_read(indirect.arguments);
    }

    if let Some(query) = command.query {
        crate::native_queries::release_query(query);
    }
    if let Some(destination) = command.destination_write {
        native_resources::release_buffer_write(destination);
    }
    if let Some(clear)=command.image_clear{native_descriptors::release_image_clear(clear);}
    for capture in command.stream_output.into_iter().flatten(){release_stream_output(capture);}
    release_vertex_bindings(command.vertices);
    release_cbv_bindings(command.cbvs);
    if let Some(index) = command.index {
        native_resources::release_buffer_range(index.range);
    }
    if let Some(depth) = command.depth {
        native_descriptors::release_rtv(depth);
    }
    release_extra_targets(command.extra_targets);
    if let Some(target) = command.target {
        native_descriptors::release_rtv(target);
    }
    if let Some(root) = command.root {
        native_shaders::release_empty_root_binding(root);
    }
    if let Some(pipeline) = command.pipeline {
        pipeline.release();
    }
}
fn release_graphics_stream(stream: GraphicsStream) {
    let mut next = stream.head;
    for _ in 0..stream.count {
        assert!(
            next != 0,
            "unique draw stream has exact retained node count"
        );
        let pointer = next as *mut GraphicsRecording;
        let node = unsafe { pointer.read() };
        next = node.next;
        release_graphics_recording(node);
        unsafe {
            ql_dx12_native_recording_free(pointer.cast());
        }
    }
    assert!(
        next == 0,
        "unique draw stream terminates at its recorded count"
    );
}
/// The queue's Operating pending owner pins this immutable chain throughout
/// synchronous normalization and actual recording. No external caller owns it.
pub unsafe fn graphics_work_at(node: usize) -> (GraphicsWork, usize) {
    let node = unsafe { &*(node as *const GraphicsRecording) };
    (node.work, node.next)
}
pub const RENDER_TARGET_BUNDLE_VERSION: u32 = 1;
pub const RENDER_TARGET_BIND: u32 = 1;
pub const RENDER_TARGET_CLEAR: u32 = 2;
pub const RENDER_TARGET_CLEAR_RECTS: u32 = 4;
pub const RENDER_TARGET_DEPTH_CLEAR: u32 = 8;
pub const RENDER_TARGET_STENCIL_CLEAR: u32 = 16;
pub const DISPATCH_GROUP_LIMIT: u32 = 65_535;
pub const COMPUTE_STREAM_LIMIT: usize = 8;
struct ComputeRecording {
    pipeline: ComputePipelineLease,
    root: EmptyRootBindingLease,
    arguments: DispatchArguments,
    constants: RootConstants,
    cbvs: CbvBindings,
    indirect:Option<IndirectRecording>,
    indirect_work:IndirectWork,
}
fn release_compute_recording(command:ComputeRecording){
    if let Some(indirect)=command.indirect {crate::native_signatures::release_signature(indirect.signature);native_resources::release_indirect_read(indirect.arguments);}
    release_cbv_bindings(command.cbvs);native_pipelines::release_compute_pipeline(command.pipeline);native_shaders::release_empty_root_binding(command.root);
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DispatchArguments {
    pub x: u32,
    pub y: u32,
    pub z: u32,
}
impl DispatchArguments {
    pub fn supported(&self) -> bool {
        self.x <= DISPATCH_GROUP_LIMIT
            && self.y <= DISPATCH_GROUP_LIMIT
            && self.z <= DISPATCH_GROUP_LIMIT
    }
}
pub fn visit_dispatch_arguments(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields { ($($name:ident),*) => { $(field(stringify!($name), "u32", core::mem::offset_of!(DispatchArguments, $name));)* }; }
    fields!(x, y, z);
}

// Keep caller float bits intact. Format-dependent conversion belongs to the
// selected Vulkan blend stage, not a global UNORM clamp in command recording.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct BlendConstants {
    pub red: u32,
    pub green: u32,
    pub blue: u32,
    pub alpha: u32,
}
impl BlendConstants {
    pub const DEFAULT: Self = Self {
        red: 0x3f800000,
        green: 0x3f800000,
        blue: 0x3f800000,
        alpha: 0x3f800000,
    };
}
impl Default for BlendConstants {
    fn default() -> Self {
        Self::DEFAULT
    }
}
pub fn visit_blend_constants(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields { ($($name:ident),*) => { $(field(stringify!($name), "u32", core::mem::offset_of!(BlendConstants, $name));)* }; }
    fields!(red, green, blue, alpha);
}
// Private bounded subset, independent of the genuine R0 ABI. Caller input is
// copied during the callback; no pointer survives recording or submission.
pub const CLEAR_RECT_LIMIT: u32 = 16;
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
pub struct ClearRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
impl ClearRect {
    fn clipped(self, extent: (u32, u32)) -> Option<Self> {
        let width = extent.0 as i32;
        let height = extent.1 as i32;
        let rect = Self {
            left: self.left.clamp(0, width),
            top: self.top.clamp(0, height),
            right: self.right.clamp(0, width),
            bottom: self.bottom.clamp(0, height),
        };
        (rect.left < rect.right && rect.top < rect.bottom).then_some(rect)
    }
}
#[derive(Clone, Copy, Default)]
struct ClearRegions {
    explicit: bool,
    count: u32,
    rectangles: [ClearRect; CLEAR_RECT_LIMIT as usize],
}
pub fn visit_clear_rect(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields { ($($name:ident),*) => {
        $(field(stringify!($name), "i32", core::mem::offset_of!(ClearRect, $name));)*
    }; }
    fields!(left, top, right, bottom);
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ClearColor {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
    pub alpha: f32,
}
impl ClearColor {
    fn within(&self, range: core::ops::RangeInclusive<f32>) -> bool {
        [self.red, self.green, self.blue, self.alpha]
            .into_iter()
            .all(|value| range.contains(&value))
    }
}

const HALF_FLOAT_FINITE_RANGE: core::ops::RangeInclusive<f32> = -65_504.0..=65_504.0;
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RenderTargetWork {
    pub flags: u32,
    pub reserved: u32,
    pub clear_red: f32,
    pub clear_green: f32,
    pub clear_blue: f32,
    pub clear_alpha: f32,
    pub rect_count: u32,
    pub rectangles: [ClearRect; CLEAR_RECT_LIMIT as usize],
}
impl RenderTargetWork {
    pub fn supported(&self) -> bool {
        if self.flags == 0
            || self.flags
                & !(RENDER_TARGET_BIND
                    | RENDER_TARGET_CLEAR
                    | RENDER_TARGET_CLEAR_RECTS
                    | RENDER_TARGET_DEPTH_CLEAR
                    | RENDER_TARGET_STENCIL_CLEAR)
                != 0
            || self.reserved != 0
        {
            return false;
        }
        if self.rect_count > CLEAR_RECT_LIMIT
            || (self.flags & RENDER_TARGET_CLEAR_RECTS != 0
                && self.flags & RENDER_TARGET_CLEAR == 0)
            || (self.flags & RENDER_TARGET_CLEAR_RECTS == 0 && self.rect_count != 0)
        {
            return false;
        }
        for (index, rect) in self.rectangles.iter().enumerate() {
            if index < self.rect_count as usize {
                let max = native_images::IMAGE_DIMENSION_LIMIT;
                if rect.clipped((max, max)) != Some(*rect) {
                    return false;
                }
            } else if *rect != ClearRect::default() {
                return false;
            }
        }
        let color = ClearColor {
            red: self.clear_red,
            green: self.clear_green,
            blue: self.clear_blue,
            alpha: self.clear_alpha,
        };

        if self.flags & (RENDER_TARGET_DEPTH_CLEAR | RENDER_TARGET_STENCIL_CLEAR) != 0 {
            return self.flags & RENDER_TARGET_CLEAR != 0
                && color.red.is_finite()
                && (0.0..=1.0).contains(&color.red)
                && (self.flags & RENDER_TARGET_DEPTH_CLEAR != 0 || color.red == 0.0)
                && color.green.is_finite()
                && (0.0..=255.0).contains(&color.green)
                && color.green == color.green as u32 as f32
                && (self.flags & RENDER_TARGET_STENCIL_CLEAR != 0 || color.green == 0.0)
                && color.blue == 0.0
                && color.alpha == 0.0;
        }
        if self.flags & RENDER_TARGET_CLEAR != 0 {
            // Genuine clear colors preserve their floating-point bits. Format
            // conversion and normalized clamping happen in Vulkan attachment clear.
            true
        } else {
            color.red == 0.0 && color.green == 0.0 && color.blue == 0.0 && color.alpha == 0.0
        }
    }
}
pub fn visit_clear_color(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields { ($($name:ident),*) => {
        $(field(stringify!($name), "f32", core::mem::offset_of!(ClearColor, $name));)*
    }; }
    fields!(red, green, blue, alpha);
}
pub fn visit_render_target_work(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields { ($($name:ident:$kind:ident),*) => {
        $(field(stringify!($name), stringify!($kind), core::mem::offset_of!(RenderTargetWork, $name));)*
    }; }
    fields!(flags: u32, reserved: u32, clear_red: f32, clear_green: f32,
        clear_blue: f32, clear_alpha: f32, rect_count: u32);
    field(
        "rectangles",
        "ClearRectArray",
        core::mem::offset_of!(RenderTargetWork, rectangles),
    );
}

/// Genuine placed-footprint/box inputs are copied at the public DDI boundary.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TextureCopyRegion {
    pub offset: u64,
    pub subresource: u64,
    pub row_pitch: u32,
    pub slice_pitch: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub format: u32,
    pub x: u32,
    pub y: u32,
    pub z: u32,
    pub box_present: u32,
    pub physical_blocks: u32,
    pub left: u32,
    pub top: u32,
    pub front: u32,
    pub right: u32,
    pub bottom: u32,
    pub back: u32,
}
pub fn visit_texture_copy_region(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields{($($n:ident:$t:ident),*)=>{$(field(stringify!($n),stringify!($t),core::mem::offset_of!(TextureCopyRegion,$n));)*};}
    fields!(offset:u64,subresource:u64,row_pitch:u32,slice_pitch:u32,width:u32,height:u32,depth:u32,format:u32,x:u32,y:u32,z:u32,box_present:u32,physical_blocks:u32,left:u32,top:u32,front:u32,right:u32,bottom:u32,back:u32);
}
impl TextureCopyRegion {
    fn normalize(
        &self,
        image: &ImageLease,
        upload: bool,
    ) -> Result<Option<ImageReadbackFootprint>, i32> {
        let extent = image.subresource_extent(self.subresource).ok_or(INVALID)?;
        if image.is_depth() &&
            (self.box_present!=0 || self.x!=0 || self.y!=0 || self.z!=0){return Err(INVALID);}
        self.normalize_geometry(extent,upload)
    }
    fn normalize_geometry(&self,extent:(u32,u32,u32),upload:bool)->Result<Option<ImageReadbackFootprint>,i32>{
        let (bw,bh,_) = native_images::formats::copy_geometry(self.format).ok_or(INVALID)?;
        if self.physical_blocks>1{return Err(INVALID);}
        let mut converted=*self;
        if self.physical_blocks!=0 {
            converted.width=self.width.checked_mul(bw).ok_or(INVALID)?;
            converted.height=self.height.checked_mul(bh).ok_or(INVALID)?;
            converted.x=self.x.checked_mul(bw).ok_or(INVALID)?;converted.y=self.y.checked_mul(bh).ok_or(INVALID)?;
            if self.box_present!=0 {converted.left=self.left.checked_mul(bw).ok_or(INVALID)?;converted.right=self.right.checked_mul(bw).ok_or(INVALID)?;converted.top=self.top.checked_mul(bh).ok_or(INVALID)?;converted.bottom=self.bottom.checked_mul(bh).ok_or(INVALID)?;}
        }
        let this=&converted;
        let (bw,bh,texel) = native_images::formats::copy_geometry(this.format).ok_or(INVALID)?;
        if this.box_present > 1
            || this.offset % IMAGE_COPY_PLACEMENT_ALIGNMENT != 0
            || !native_images::supported_extent(this.width, this.height)
            || this.depth == 0
            || this.depth > native_images::IMAGE_VOLUME_DIMENSION_LIMIT
            || this.row_pitch % IMAGE_COPY_ROW_ALIGNMENT != 0
            || this
                .width
                .div_ceil(bw).checked_mul(texel)
                .is_none_or(|row| this.row_pitch < row)
            || this.row_pitch.checked_mul(this.height.div_ceil(bh)) != Some(this.slice_pitch)
        {
            return Err(INVALID);
        }
        let physical = (this.width, this.height, this.depth);
        let source = if upload { physical } else { extent };
        let destination = if upload { extent } else { physical };
        let first = if this.box_present != 0 {
            (this.left, this.top, this.front)
        } else {
            (0, 0, 0)
        };
        let mut last = if this.box_present != 0 {
            (this.right, this.bottom, this.back)
        } else {
            source
        };
        if this.physical_blocks!=0 && bw>1 {
            if upload {
                let available=(destination.0.checked_sub(this.x).ok_or(INVALID)?,destination.1.checked_sub(this.y).ok_or(INVALID)?);
                let span=(last.0.checked_sub(first.0).ok_or(INVALID)?,last.1.checked_sub(first.1).ok_or(INVALID)?);
                if span.0>available.0 && span.0==available.0.div_ceil(bw)*bw{last.0=first.0+available.0;}
                if span.1>available.1 && span.1==available.1.div_ceil(bh)*bh{last.1=first.1+available.1;}
            }else{
                if last.0>source.0 && last.0==source.0.div_ceil(bw)*bw{last.0=source.0;}
                if last.1>source.1 && last.1==source.1.div_ceil(bh)*bh{last.1=source.1;}
            }
        }
        if first.0 > last.0
            || first.1 > last.1
            || first.2 > last.2
            || last.0 > source.0
            || last.1 > source.1
            || last.2 > source.2
        {
            return Err(INVALID);
        }
        let size = (last.0 - first.0, last.1 - first.1, last.2 - first.2);
        if this
            .x
            .checked_add(size.0)
            .is_none_or(|end| end > destination.0)
            || this
                .y
                .checked_add(size.1)
                .is_none_or(|end| end > destination.1)
            || this
                .z
                .checked_add(size.2)
                .is_none_or(|end| end > destination.2)
        {
            return Err(INVALID);
        }
        if size.0 == 0 || size.1 == 0 || size.2 == 0 {
            return Ok(None);
        }
        let buffer = if upload {
            first
        } else {
            (this.x, this.y, this.z)
        };
        let image = if upload {
            (this.x, this.y, this.z)
        } else {
            first
        };
        if buffer.0%bw!=0 || buffer.1%bh!=0 || image.0%bw!=0 || image.1%bh!=0
            || (size.0%bw!=0 && image.0+size.0!=extent.0)
            || (size.1%bh!=0 && image.1+size.1!=extent.1) {return Err(INVALID);}
        let offset = this
            .offset
            .checked_add(u64::from(buffer.2) * u64::from(this.slice_pitch))
            .and_then(|v| v.checked_add(u64::from(buffer.1/bh) * u64::from(this.row_pitch)))
            .and_then(|v| v.checked_add(u64::from(buffer.0/bw) * u64::from(texel)))
            .ok_or(INVALID)?;
        let footprint = ImageReadbackFootprint {
            offset,
            source_subresource: this.subresource,
            row_pitch: this.row_pitch,
            slice_pitch: this.slice_pitch,
            width: size.0,
            height: size.1,
            depth: size.2,
            format: this.format,
            destination_x: image.0,
            destination_y: image.1,
            destination_z: image.2,
            reserved: 0,
        };
        footprint.region_byte_extent().ok_or(INVALID)?;
        Ok(Some(footprint))
    }
}
impl ImageReadbackFootprint {
    pub fn region_byte_extent(&self) -> Option<u64> { self.transfer_byte_extent(false,1) }
    pub(crate) fn tile_byte_extent(&self,samples:u32) -> Option<u64> { self.transfer_byte_extent(true,samples) }
    fn transfer_byte_extent(&self,tile:bool,samples:u32) -> Option<u64> {
        let (bw,bh,texel) = native_images::formats::copy_geometry(self.format)?;
        let row_bytes = self.width.div_ceil(bw).checked_mul(texel)?.checked_mul(samples)?;
        let rows=self.height.div_ceil(bh);
        if self.reserved != 0
            || !native_images::supported_extent(self.width, self.height)
            || self.depth == 0
            || self.depth > native_images::IMAGE_VOLUME_DIMENSION_LIMIT
            || self.row_pitch == 0
            || self.row_pitch % if tile{texel}else{IMAGE_COPY_ROW_ALIGNMENT} != 0
            || self.row_pitch < row_bytes
            || self.slice_pitch % self.row_pitch != 0
            || self.slice_pitch / self.row_pitch < rows
            || self.offset % u64::from(if native_images::formats::rgb32(self.format){4}else{texel}) != 0
            || self.destination_x%bw!=0 || self.destination_y%bh!=0
        {
            return None;
        }
        let bytes = u64::from(self.depth - 1)
            .checked_mul(u64::from(self.slice_pitch))?
            .checked_add(u64::from(rows - 1) * u64::from(self.row_pitch))?
            .checked_add(u64::from(row_bytes))?;
        (self.offset.checked_add(bytes)? <= crate::resources::MAX_BUFFER_BYTES).then_some(bytes)
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_texture_region_record(
    storage: usize,
    cookie: u64,
    image_resource: usize,
    image_cookie: u64,
    buffer: usize,
    buffer_cookie: u64,
    region: *const TextureCopyRegion,
    upload: u32,
) -> i32 {
    if region.is_null() || upload > 1 {
        return INVALID;
    }
    let admitted = with_registry(|r| {
        let i = r.list(storage, cookie).ok_or(INVALID)?;
        let list = &r.lists[i];
        if list.operating {
            return Err(BUSY);
        }
        if !public_work_stream(list)
            || list.phase != Phase::Recording
        {
            return Err(INVALID);
        }
        Ok((list.device, list.device_cookie))
    });
    let (device, device_cookie) = match admitted {
        Ok(v) => v,
        Err(e) => return e,
    };
    let image = match native_images::retain_recorded_image(
        device,
        device_cookie,
        image_resource,
        image_cookie,
    ) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let normalized = unsafe { region.read() }.normalize(&image, upload != 0);
    native_images::release_initialized_image(image);
    match normalized {
        Ok(Some(footprint)) => record_texture_transfer(
            storage,
            cookie,
            image_resource,
            image_cookie,
            buffer,
            buffer_cookie,
            footprint,
            upload != 0,
            1,
        ),
        Ok(None) => 0,
        Err(e) => e,
    }
}

pub const IMAGE_COPY_ROW_ALIGNMENT: u32 = 256;
pub const IMAGE_COPY_PLACEMENT_ALIGNMENT: u64 = 512;
pub const IMAGE_COPY_DEPTH: u32 = 1;
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ImageReadbackFootprint {
    pub offset: u64,
    pub source_subresource: u64,
    pub row_pitch: u32,
    pub slice_pitch: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub format: u32,
    pub destination_x: u32,
    pub destination_y: u32,
    pub destination_z: u32,
    pub reserved: u32,
}
impl ImageReadbackFootprint {
    pub fn byte_extent(&self) -> Option<u64> {
        let (bw,bh,texel_bytes) = native_images::formats::copy_geometry(self.format)?;
        let row_bytes = self.width.div_ceil(bw).checked_mul(texel_bytes)?;
        let rows=self.height.div_ceil(bh);
        let slice_bytes = self.row_pitch.checked_mul(rows)?;
        // The buffer footprint covers each preceding slice and the final
        // slice through its last texel, excluding the final row's padding.
        let preceding_slices = u64::from(self.depth.checked_sub(1)?);
        let preceding_rows = u64::from(rows.checked_sub(1)?);
        let active_bytes = u64::from(slice_bytes)
            .checked_mul(preceding_slices)?
            .checked_add(u64::from(self.row_pitch).checked_mul(preceding_rows)?)?
            .checked_add(u64::from(row_bytes))?;
        if self.destination_x != 0
            || self.destination_y != 0
            || self.destination_z != 0
            || self.reserved != 0
            || !native_images::supported_extent(self.width, self.height)
            || self.depth > native_images::IMAGE_VOLUME_DIMENSION_LIMIT
            || self.row_pitch < row_bytes
            || self.row_pitch % IMAGE_COPY_ROW_ALIGNMENT != 0
            || self.slice_pitch != slice_bytes
            || self.offset % IMAGE_COPY_PLACEMENT_ALIGNMENT != 0
            || self.offset.checked_add(active_bytes)? > crate::resources::MAX_BUFFER_BYTES
        {
            return None;
        }
        Some(active_bytes)
    }
}
pub fn visit_image_readback_footprint(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields { ($($name:ident:$kind:ident),*) => {
        $(field(stringify!($name), stringify!($kind), core::mem::offset_of!(ImageReadbackFootprint, $name));)*
    }; }
    fields!(offset:u64, source_subresource:u64, row_pitch:u32, slice_pitch:u32, width:u32, height:u32, depth:u32, format:u32, destination_x:u32, destination_y:u32, destination_z:u32, reserved:u32);
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ImageUploadFootprint {
    pub offset: u64,
    pub destination_subresource: u64,
    pub row_pitch: u32,
    pub slice_pitch: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub format: u32,
    pub destination_x: u32,
    pub destination_y: u32,
    pub destination_z: u32,
    pub reserved: u32,
}
impl ImageUploadFootprint {
    pub fn byte_extent(&self) -> Option<u64> {
        // Both directions obey identical physical buffer placement/row/slice
        // constraints. Preserve separate genuine source/destination naming.
        ImageReadbackFootprint {
            source_subresource: self.destination_subresource,
            offset: self.offset,
            row_pitch: self.row_pitch,
            slice_pitch: self.slice_pitch,
            width: self.width,
            height: self.height,
            depth: self.depth,
            format: self.format,
            destination_x: self.destination_x,
            destination_y: self.destination_y,
            destination_z: self.destination_z,
            reserved: self.reserved,
        }
        .byte_extent()
    }
}
pub fn visit_image_upload_footprint(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields { ($($name:ident:$kind:ident),*) => {
        $(field(stringify!($name), stringify!($kind), core::mem::offset_of!(ImageUploadFootprint, $name));)*
    }; }
    fields!(offset:u64, destination_subresource:u64, row_pitch:u32, slice_pitch:u32, width:u32, height:u32, depth:u32, format:u32, destination_x:u32, destination_y:u32, destination_z:u32, reserved:u32);
}

pub const RASTER_ARRAY_LIMIT:usize=16;
#[repr(C)]
#[derive(Clone,Copy,Default)]
pub struct RasterArrays {
    pub enabled:u32,pub viewport_count:u32,pub scissor_count:u32,pub reserved:u32,
    pub states:[DirectState;RASTER_ARRAY_LIMIT],
}
impl RasterArrays {
    pub fn supported(&self)->bool {
        self.enabled==1 && self.reserved==0 && self.viewport_count<=16 && self.scissor_count<=16
            && self.states[..self.viewport_count.min(16) as usize].iter().all(DirectState::runtime_viewport_valid)
            && self.states[..self.scissor_count.min(16) as usize].iter().all(DirectState::runtime_scissor_valid)
    }
    const fn empty()->Self{Self{enabled:0,viewport_count:0,scissor_count:0,reserved:0,states:[DirectState{viewport_x:0.,viewport_y:0.,viewport_width:0.,viewport_height:0.,min_depth:0.,max_depth:0.,scissor_left:0,scissor_top:0,scissor_right:0,scissor_bottom:0,stencil_reference:0};RASTER_ARRAY_LIMIT]}}
}
pub fn visit_raster_arrays(mut f:impl FnMut(&str,&str,usize)){
    f("enabled","u32",core::mem::offset_of!(RasterArrays,enabled));f("viewport_count","u32",core::mem::offset_of!(RasterArrays,viewport_count));
    f("scissor_count","u32",core::mem::offset_of!(RasterArrays,scissor_count));f("reserved","u32",core::mem::offset_of!(RasterArrays,reserved));
    f("states","DirectStateArray",core::mem::offset_of!(RasterArrays,states));
}
pub const DIRECT_TOPOLOGY_TRIANGLELIST: u32 = 4;
// Vulkan guarantees at least 4096 in maxViewportDimensions. This conservative
// floor subset needs no extra physical-limit query for state-only recording.
pub const DIRECT_VIEWPORT_FLOOR_BOUND: u32 = 4096;
const DIRECT_TOPOLOGY_SET: u32 = 1;
const DIRECT_VIEWPORT_SET: u32 = 2;
const DIRECT_SCISSOR_SET: u32 = 4;
const DIRECT_COMPLETE_STATE: u32 = DIRECT_TOPOLOGY_SET | DIRECT_VIEWPORT_SET | DIRECT_SCISSOR_SET;

/// Immutable linked-in command snapshot. C receives a generated exact layout;
/// Rust validates the guaranteed-floor subset; C converts D3D positive-height
/// viewport coordinates into Vulkan negative-height coordinates. No image,
/// render pass, draw or rasterized output behavior is implied by these states.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DirectState {
    pub viewport_x: f32,
    pub viewport_y: f32,
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub min_depth: f32,
    pub max_depth: f32,
    pub scissor_left: i32,
    pub scissor_top: i32,
    pub scissor_right: i32,
    pub scissor_bottom: i32,
    pub stencil_reference: u32,
}
impl DirectState {
    fn runtime_viewport_valid(&self)->bool {
        [self.viewport_x,self.viewport_y,self.viewport_width,self.viewport_height,self.min_depth,self.max_depth].into_iter().all(f32::is_finite)
            && self.viewport_width>=0. && self.viewport_height>=0. && self.viewport_width<=32768. && self.viewport_height<=32768.
            && self.viewport_x>=-32768. && self.viewport_y>=-32768.
            && f64::from(self.viewport_x)+f64::from(self.viewport_width)<=32767.
            && f64::from(self.viewport_y)+f64::from(self.viewport_height)<=32767.
            && self.min_depth>=0. && self.min_depth<=self.max_depth && self.max_depth<=1.
    }
    fn runtime_scissor_valid(&self)->bool {self.scissor_left<=self.scissor_right && self.scissor_top<=self.scissor_bottom}
    fn capture()->Self{Self{viewport_width:1.0,viewport_height:1.0,max_depth:1.0,scissor_right:1,scissor_bottom:1,..Self::default()}}
    fn viewport_valid(&self) -> bool {
        let values = [
            self.viewport_x,
            self.viewport_y,
            self.viewport_width,
            self.viewport_height,
            self.min_depth,
            self.max_depth,
        ];
        values.into_iter().all(f32::is_finite)
            && self.viewport_x >= 0.0
            && self.viewport_y >= 0.0
            && self.viewport_width > 0.0
            && self.viewport_height > 0.0
            && f64::from(self.viewport_x) + f64::from(self.viewport_width)
                <= f64::from(DIRECT_VIEWPORT_FLOOR_BOUND)
            && f64::from(self.viewport_y) + f64::from(self.viewport_height)
                <= f64::from(DIRECT_VIEWPORT_FLOOR_BOUND)
            && self.min_depth >= 0.0
            && self.min_depth <= self.max_depth
            && self.max_depth <= 1.0
    }
    fn scissor_valid(&self) -> bool {
        self.scissor_left >= 0
            && self.scissor_top >= 0
            && self.scissor_left < self.scissor_right
            && self.scissor_top < self.scissor_bottom
            && self.scissor_right <= DIRECT_VIEWPORT_FLOOR_BOUND as i32
            && self.scissor_bottom <= DIRECT_VIEWPORT_FLOOR_BOUND as i32
    }
    pub fn supported(&self) -> bool {
        self.viewport_valid() && self.scissor_valid()
    }
}
pub fn visit_direct_state(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields {
        ($($name:ident:$kind:ident),* $(,)?) => {
            $(field(stringify!($name), stringify!($kind),
                core::mem::offset_of!(DirectState, $name));)*
        };
    }
    fields!(viewport_x:f32, viewport_y:f32, viewport_width:f32, viewport_height:f32,
        min_depth:f32, max_depth:f32, scissor_left:i32, scissor_top:i32,
        scissor_right:i32, scissor_bottom:i32, stencil_reference:u32);
}

pub const COMPUTE_DISPATCH_DIMENSION: u32 = 1;
pub const COMPLETION_VERSION: u32 = 1;
pub const RECORDING_INFO_VERSION: u32 = 1;
pub const RESET_SLOT: u32 = 0;
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RecordingInfo {
    pub version: u32,
    pub bytes: u32,
    pub recording: u32,
    pub reserved: u32,
    pub generation: u64,
    pub id: u64,
}
pub fn visit_recording_info(mut field: impl FnMut(&str, &str, usize)) {
    field(
        "version",
        "u32",
        core::mem::offset_of!(RecordingInfo, version),
    );
    field("bytes", "u32", core::mem::offset_of!(RecordingInfo, bytes));
    field(
        "recording",
        "u32",
        core::mem::offset_of!(RecordingInfo, recording),
    );
    field(
        "reserved",
        "u32",
        core::mem::offset_of!(RecordingInfo, reserved),
    );
    field(
        "generation",
        "u64",
        core::mem::offset_of!(RecordingInfo, generation),
    );
    field("id", "u64", core::mem::offset_of!(RecordingInfo, id));
}
pub const IDLE: u32 = 0;
pub const PENDING: u32 = 1;
pub const COMPLETE: u32 = 2;
const CAPACITY: usize = 64;
const COPY_BATCH_LIMIT: usize = crate::native_transfer::COPY_BATCH_LIMIT as usize;
const COPY_EXTRA_LIMIT: usize = COPY_BATCH_LIMIT - 1;
const INVALID: i32 = 0x8007_0057u32 as i32;
const NO_INTERFACE: i32 = 0x8000_4002u32 as i32;
const NO_MEMORY: i32 = 0x8007_000Eu32 as i32;
const FAIL: i32 = 0x8000_4005u32 as i32;
const BUSY: i32 = 0x887A_000Au32 as i32;

unsafe extern "C" {
    fn ql_dx12_policy_lock();
    fn ql_dx12_policy_unlock();
    fn ql_dx12_native_queue_prepare(adapter: usize) -> i32;
    fn ql_dx12_native_parent_status(adapter: usize) -> i32;
    fn ql_dx12_native_parent_status_locked(adapter: usize) -> i32;
    fn ql_dx12_native_empty_submit(
        adapter: usize,
        pool: usize,
        result: *mut TransferResult,
    ) -> i32;
    fn ql_dx12_native_transfer_submit(
        adapter: usize,
        pool: usize,
        command: *const TransferCommand,
        result: *mut TransferResult,
    ) -> i32;
    fn ql_dx12_native_compute_submit(
        adapter: usize,
        pool: usize,
        count: u32,
        pipelines: *const usize,
        arguments: *const DispatchArguments,
        constants: *const RootConstants,
        indirect:*const IndirectWork,
        result: *mut TransferResult,
    ) -> i32;
    fn ql_dx12_native_render_target_submit(
        adapter: usize,
        pool: usize,
        binding: usize,
        clear: usize,
        work: *const RenderTargetWork,
        output: *mut TransferResult,
    ) -> i32;
    fn ql_dx12_native_direct_submit(
        adapter: usize,
        pool: usize,
        pipeline: usize,
        state: *const DirectState,
        result: *mut TransferResult,
    ) -> i32;
    fn ql_dx12_native_image_copy_submit(
        adapter: usize,
        pool: usize,
        source: u64,
        destination: u64,
        output: *mut TransferResult,
    ) -> i32;
    fn ql_dx12_native_color_resolve_submit(
        adapter: usize,
        pool: usize,
        source: u64,
        destination: u64,
        source_layer: u32,
        destination_layer: u32,
        output: *mut TransferResult,
    ) -> i32;
    fn ql_dx12_native_image_transition_submit(
        adapter: usize,
        pool: usize,
        image_token: u64,
        layer: u32,
        output: *mut TransferResult,
    ) -> i32;
    fn ql_dx12_native_image_readback_submit(
        adapter: usize,
        pool: usize,
        image_token: u64,
        layer: u32,
        buffer_token: u64,
        footprint: *const ImageReadbackFootprint,
        output: *mut TransferResult,
    ) -> i32;
    fn ql_dx12_native_draw_indexed_submit(
        adapter: usize,
        pool: usize,
        pipeline: usize,
        target: usize,
        depth_target: usize,
        state: *const DirectState,
        indexed: *const IndexedWork,
        constants: *const BlendConstants,
        output: *mut TransferResult,
    ) -> i32;
    fn ql_dx12_native_draw_submit(
        adapter: usize,
        pool: usize,
        pipeline: usize,
        target: usize,
        depth_target: usize,
        state: *const DirectState,
        arguments: *const DrawArguments,
        constants: *const BlendConstants,
        output: *mut TransferResult,
    ) -> i32;
    fn ql_dx12_native_image_upload_submit(
        adapter: usize,
        pool: usize,
        image_token: u64,
        layer: u32,
        buffer_token: u64,
        footprint: *const ImageUploadFootprint,
        output: *mut TransferResult,
    ) -> i32;
    fn ql_dx12_wddm_context_create_with_wait(
        callbacks: *const native_objects::WddmQueueCallbacks,
        wait_cpu: usize,
        runtime_queue: usize,
        adapter: usize,
        owner: *mut usize,
    ) -> i32;
    fn ql_dx12_wddm_paging_prepare(owner: usize, output: *mut core::ffi::c_void) -> i32;
    fn ql_dx12_wddm_submission_begin_history(owner:usize,count:u32,markers:*const NativeHistoryMarker)->i32;
    fn ql_dx12_wddm_submission_end(owner:usize);
    fn ql_dx12_wddm_queue_close(owner: usize) -> i32;
    fn ql_dx12_native_transfer_submit_many(
        adapter: usize,
        pool: usize,
        count: u32,
        commands: *const TransferCommand,
        result: *mut TransferResult,
    ) -> i32;
    fn ql_dx12_native_transfer_poll(adapter: usize, result: *mut TransferResult) -> i32;
    fn ql_dx12_native_transfer_drain(adapter: usize, result: *mut TransferResult) -> i32;
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Completion {
    pub version: u32,
    pub bytes: u32,
    pub state: u32,
    pub reserved: u32,
    pub submitted: u64,
    pub completed: u64,
}
#[derive(Clone, Copy, PartialEq)]
enum State {
    Vacant,
    Creating,
    Live,
    Retiring,
}
#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Recording,
    Invalid,
    Closed,
    Pending,
    Complete,
}
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Copy,
    Compute,
    Direct,
}

#[derive(Clone, Copy, PartialEq)]
enum DirectMode {
    BufferCopy,
    ImageCopy,
    State,
    RenderTarget,
    ImageTransition,
    ImageReadback,
    ImageUpload,
    Draw,
}
// Public transfers retain the selected subresource and its declared final state.
// The private version1 transaction keeps its explicit closing-barrier contract.
struct ImageReadbackRecording {
    buffer: native_resources::ReadbackLease,
    footprint: ImageReadbackFootprint,
}
struct ImageUploadRecording {
    buffer: native_resources::UploadLease,
    footprint: ImageUploadFootprint,
}
struct ImageTransitionRecording {
    copy_state: u32,
    boundary_state:u32,
    final_state:u32,
    image: ImageLease,
    resource: usize,
    cookie: u64,
    layer: u32,
    closed: bool,
    readback: Option<ImageReadbackRecording>,
    upload: Option<ImageUploadRecording>,
}
impl ImageTransitionRecording {
    fn ready(&self,persistent:bool)->bool{
        self.closed || persistent
    }
    fn covers_layer(&self, layer: u64) -> bool {
        layer < u64::from(self.image.array_layers())*u64::from(self.image.mip_levels())
            && (self.layer == u32::MAX || layer == u64::from(self.layer))
    }
}

fn transition_layer(image: &ImageLease, subresource: u32) -> Option<u32> {
    match subresource {
        u32::MAX if image.array_layers() == 1 && image.mip_levels()==1 => Some(0),
        u32::MAX => Some(u32::MAX),
        layer if u64::from(layer) < u64::from(image.array_layers())*u64::from(image.mip_levels()) => Some(layer),
        _ => None,
    }
}

const RESOLVE_DEST: u32 = 0x1000;
const RESOLVE_SOURCE: u32 = 0x2000;
struct ResolveRecording {
    source: ImageLease,
    destination: ImageLease,
    source_layer: u32,
    destination_layer: u32,
}

struct ClearRecording {
    target: RtvLease,
    depth_stencil_flags: u32,
    color: ClearColor,
    regions: ClearRegions,
}

/// A bound pipeline keeps its stage kind in the owner type; a DIRECT command
/// cannot reinterpret a compute owner or release a graphics lease as compute.
enum PipelineBinding {
    Compute(ComputePipelineLease),
    Graphics(GraphicsPipelineLease),
}
impl PipelineBinding {
    fn adapter(&self) -> usize {
        match self {
            Self::Compute(lease) => lease.adapter(),
            Self::Graphics(lease) => lease.adapter(),
        }
    }
    fn owner(&self) -> usize {
        match self {
            Self::Compute(lease) => lease.owner(),
            Self::Graphics(lease) => lease.owner(),
        }
    }
    fn root_identity(&self) -> native_shaders::RootIdentity {
        match self {
            Self::Compute(lease) => lease.root_identity(),
            Self::Graphics(lease) => lease.root_identity(),
        }
    }
    fn matches_rtv(&self, target: &RtvLease) -> bool {
        matches!(self, Self::Graphics(lease) if lease.render_target_count()==1 && lease.render_target_format() == target.format() && lease.sample_count() == target.sample_count())
    }

    fn matches_dsv(&self, depth: Option<&RtvLease>,allow_absent:bool) -> bool {
        match self {
            Self::Graphics(lease) => match depth {
                Some(depth) => {
                    lease.depth_format() == depth.format()
                        && lease.sample_count() == depth.sample_count()
                        && (depth.read_only_flags() & native_descriptors::READ_ONLY_DEPTH == 0
                            || !lease.depth_write())
                        && (depth.read_only_flags() & native_descriptors::READ_ONLY_STENCIL == 0
                            || !lease.stencil_write())
                }
                None => allow_absent || lease.depth_format() == 0,
            },
            Self::Compute(_) => depth.is_none(),
        }
    }
    fn matches_topology(&self, topology: u32) -> bool {
        match self {
            Self::Graphics(p) => {
                native_pipelines::topology_class(topology) == Some(p.topology_class())
            }
            _ => false,
        }
    }
    fn kind(&self) -> Kind {
        match self {
            Self::Compute(_) => Kind::Compute,
            Self::Graphics(_) => Kind::Direct,
        }
    }
    fn release(self) {
        match self {
            Self::Compute(lease) => native_pipelines::release_compute_pipeline(lease),
            Self::Graphics(lease) => native_pipelines::release_graphics_pipeline(lease),
        }
    }
}
/// Graphics and compute root signatures/arguments are independent API state.
/// Keep the selected bank in the existing recording fields; swapping banks does
/// not change either API binding or the snapshots already owned by commands.
struct RootArguments {
    root: Option<EmptyRootBindingLease>,
    values: [u32;64],
    cbvs: CbvBindings,
    tables: [u64;64],
}
impl RootArguments {
    const fn empty()->Self { Self {root:None,values:[0;64],cbvs:CbvBindings::new(),tables:[0;64]} }
}
impl Default for RootArguments { fn default()->Self { Self::empty() } }
struct List {
    bundle:bool,
    bundle_readers:u32,
    bundle_replaying:bool,
    bundle_error:i32,
    bundle_commands:bundles::Tape,
    bundle_uses:usize,
    scheduled_owner: u64,
    state: State,
    phase: Phase,
    kind: Kind,
    operating: bool,
    device: usize,
    device_cookie: u64,
    storage: usize,
    runtime_list: usize,
    runtime_error: usize,
    cookie: u64,
    claim: u64,
    allocator: Option<AllocatorLease>,
    copy: Option<CopyLease>,
    extra_copies: [Option<CopyLease>; COPY_EXTRA_LIMIT],
    buffer_states: BufferStateHistory,
    sampled_states: ImageStateHistory,
    split_ledger: usize,
    pipeline: Option<PipelineBinding>,
    root: Option<EmptyRootBindingLease>,
    root_values: [u32; 64],
    root_stage: Kind,
    other_root: RootArguments,
    cbv_bindings: CbvBindings,
    shader_heaps: [Option<native_descriptors::ShaderHeapLease>; 2],
    table_handles: [u64; 64],
    dispatched: bool,
    direct_state: DirectState,
    raster_arrays:RasterArrays,
    draw_arguments: DrawArguments,
    index_binding: Option<IndexBinding>,
    so_views:[StreamOutputView;4],
    vertex_bindings: VertexBindings,
    indexed_arguments: Option<IndexedArguments>,
    dispatch_arguments: DispatchArguments,
    graphics_stream: GraphicsStream,
    active_queries: usize,
    blend_constants: BlendConstants,
    direct_flags: u32,
    direct_topology: u32,
    direct_mode: DirectMode,
    render_target: Option<RtvLease>,
    extra_render_targets: [Option<RtvLease>; 7],
    depth_target: Option<RtvLease>,
    clear: Option<ClearRecording>,
    image_transition: Option<ImageTransitionRecording>,
    image_copy_peer: Option<ImageTransitionRecording>,
    image_copy_recorded: bool,
    resolve: Option<ResolveRecording>,
    generation: u64,
    id: u64,
    recording: Option<native_objects::AllocatorRecordingAssociation>,
}
impl List {
    const fn vacant() -> Self {
        Self {
            bundle:false,bundle_readers:0,bundle_replaying:false,bundle_error:0,bundle_commands:bundles::Tape::EMPTY,bundle_uses:0,
            scheduled_owner: 0,
            state: State::Vacant,
            phase: Phase::Recording,
            kind: Kind::Copy,
            operating: false,
            device: 0,
            device_cookie: 0,
            storage: 0,
            runtime_list: 0,
            runtime_error: 0,
            cookie: 0,
            claim: 0,
            allocator: None,
            copy: None,
            extra_copies: [const { None }; COPY_EXTRA_LIMIT],
            buffer_states: BufferStateHistory::empty(),
            sampled_states: ImageStateHistory::empty(),
            split_ledger: 0,
            pipeline: None,
            root: None,
            root_values: [0; 64],
            root_stage: Kind::Copy,
            other_root: RootArguments::empty(),
            cbv_bindings: CbvBindings::new(),
            shader_heaps: [None, None],
            table_handles: [0; 64],
            dispatched: false,
            raster_arrays:RasterArrays::empty(),
            direct_state: DirectState {
                viewport_x: 0.0,
                viewport_y: 0.0,
                viewport_width: 0.0,
                viewport_height: 0.0,
                min_depth: 0.0,
                max_depth: 0.0,
                scissor_left: 0,
                scissor_top: 0,
                scissor_right: 0,
                scissor_bottom: 0,
                stencil_reference: 0,
            },
            draw_arguments: DrawArguments {
                vertices: 0,
                instances: 0,
                first_vertex: 0,
                first_instance: 0,
            },
            index_binding: None,
            so_views:[StreamOutputView{address:0,bytes:0,counter:0};4],
            vertex_bindings: VertexBindings::new(),
            indexed_arguments: None,
            blend_constants: BlendConstants::DEFAULT,
            dispatch_arguments: DispatchArguments { x: 0, y: 0, z: 0 },
            graphics_stream: GraphicsStream::new(),
            active_queries: 0,
            direct_flags: 0,
            direct_topology: 0,
            direct_mode: DirectMode::State,
            render_target: None,
            extra_render_targets: [const { None }; 7],
            depth_target: None,
            clear: None,
            image_transition: None,
            image_copy_peer: None,
            image_copy_recorded: false,
            resolve: None,
            generation: 0,
            id: 0,
            recording: None,
        }
    }
}
/// A queue owns these unique typed references after submission is attempted.
/// Returning them to an unchanged completed list preserves its previous lifetime
/// contract; reset/reused origins instead release them after actual completion.
struct RecordingOwners {
    bundle_commands:bundles::Tape,
    bundle_uses:usize,
    allocator: Option<AllocatorLease>,
    copy: Option<CopyLease>,
    extra_copies: [Option<CopyLease>; COPY_EXTRA_LIMIT],
    buffer_states: BufferStateHistory,
    sampled_states: ImageStateHistory,
    split_ledger: usize,
    pipeline: Option<PipelineBinding>,
    root: Option<EmptyRootBindingLease>,
    root_values: [u32; 64],
    root_stage: Kind,
    other_root: RootArguments,
    cbv_bindings: CbvBindings,
    shader_heaps: [Option<native_descriptors::ShaderHeapLease>; 2],
    table_handles: [u64; 64],
    dispatched: bool,
    direct_state: DirectState,
    raster_arrays:RasterArrays,
    draw_arguments: DrawArguments,
    index_binding: Option<IndexBinding>,
    so_views:[StreamOutputView;4],
    vertex_bindings: VertexBindings,
    indexed_arguments: Option<IndexedArguments>,
    dispatch_arguments: DispatchArguments,
    graphics_stream: GraphicsStream,
    active_queries: usize,
    blend_constants: BlendConstants,
    direct_flags: u32,
    direct_topology: u32,
    render_target: Option<RtvLease>,
    extra_render_targets: [Option<RtvLease>; 7],
    depth_target: Option<RtvLease>,
    clear: Option<ClearRecording>,
    image_transition: Option<ImageTransitionRecording>,
    image_copy_peer: Option<ImageTransitionRecording>,
    image_copy_recorded: bool,
    resolve: Option<ResolveRecording>,
}
#[derive(Clone, Copy)]
struct ListOrigin {
    index: usize,
    storage: usize,
    cookie: u64,
    generation: u64,
}
// One recording generation owns the nodes. Immutable backward links give each
// consumed draw a state snapshot without copying all prior barriers per binding.
#[derive(Default)]
struct ImageStateHistory {head:usize,tail:usize}
impl ImageStateHistory {const fn empty()->Self{Self{head:0,tail:0}}}
struct SampledStateRecording {
    next:usize,
    previous:usize,
    subresource:u32,
    image: ImageLease,
    resource: usize,
    cookie: u64,
    current: u32,
}
fn recorded_image_state(mut point:usize,resource:usize,cookie:u64,subresource:u32)->Option<u32>{
    while point!=0{
        let state=unsafe{&*(point as *const SampledStateRecording)};point=state.previous;
        if state.resource==resource && state.cookie==cookie && (state.subresource==subresource || state.subresource==u32::MAX){return Some(state.current);}
    }None
}
fn release_image_states(history:ImageStateHistory){
    let mut next=history.head;
    while next!=0{
        let state=unsafe{(next as *const SampledStateRecording).read()};
        unsafe{ql_dx12_native_recording_free(next as *mut core::ffi::c_void);}next=state.next;
        native_images::release_initialized_image(state.image);
    }
}
// Immutable state tails are shared by consumed descriptor snapshots. Each
// generation owns its full history until every submitted consumer retires.
#[derive(Default)]
struct BufferStateHistory {
    head: usize,
    tail: usize,
}
impl BufferStateHistory {
    const fn empty() -> Self {
        Self { head: 0, tail: 0 }
    }
    fn append(&mut self, memory: usize) {
        let point = unsafe { &mut *(memory as *mut BufferStateRecording) };
        point.previous = self.tail;
        if self.tail != 0 {
            unsafe {
                (*(self.tail as *mut BufferStateRecording)).next = memory;
            }
        } else {
            self.head = memory;
        }
        self.tail = memory;
    }
}
struct BufferStateRecording {
    next: usize,
    previous: usize,
    owner: native_resources::BufferStateLease,
    current: u32,
}
fn recorded_buffer_point(mut tail: usize, resource: usize, cookie: u64) -> Option<(u32, u32)> {
    while tail != 0 {
        let state = unsafe { &*(tail as *const BufferStateRecording) };
        tail = state.previous;
        if state.owner.resource == resource && state.owner.resource_cookie == cookie {
            return Some((state.current, state.owner.initial));
        }
    }
    None
}
fn recorded_buffer_state(tail: usize, resource: usize, cookie: u64) -> Option<u32> {
    recorded_buffer_point(tail, resource, cookie).map(|s| s.0)
}
fn release_buffer_states(history: BufferStateHistory) {
    let mut next = history.head;
    while next != 0 {
        let memory = next as *mut BufferStateRecording;
        let state = unsafe { memory.read() };
        next = state.next;
        unsafe {
            ql_dx12_native_recording_free(memory.cast());
        }
        native_resources::release_buffer_state(state.owner);
    }
}
fn release_split_ledger(ledger: usize) {
    if ledger != 0 {
        unsafe {
            ql_dx12_native_recording_free(ledger as *mut core::ffi::c_void);
        }
    }
}
fn split_ledger_ref(list: &List) -> Option<&crate::native_command_streams::SubresourceStateLedger> {
    if list.split_ledger == 0 {
        None
    } else {
        Some(unsafe {
            &*(list.split_ledger as *const crate::native_command_streams::SubresourceStateLedger)
        })
    }
}
fn ensure_split_ledger_mut(
    list: &mut List,
) -> Result<&mut crate::native_command_streams::SubresourceStateLedger, i32> {
    if list.split_ledger == 0 {
        let memory = unsafe {
            ql_dx12_native_recording_allocate(core::mem::size_of::<
                crate::native_command_streams::SubresourceStateLedger,
            >())
        } as *mut crate::native_command_streams::SubresourceStateLedger;
        if memory.is_null() {
            return Err(NO_MEMORY);
        }
        unsafe {
            memory.write(crate::native_command_streams::SubresourceStateLedger::new());
        }
        list.split_ledger = memory as usize;
    }
    Ok(unsafe {
        &mut *(list.split_ledger as *mut crate::native_command_streams::SubresourceStateLedger)
    })
}
// Public buffer commands share the growable command history. Frozen private
// bundles retain their original separate transaction rules.
fn public_work_stream(list: &List) -> bool {
    list.runtime_error != 0
        && match list.kind {
            Kind::Direct => list.direct_mode == DirectMode::Draw,
            Kind::Compute | Kind::Copy => list.direct_mode == DirectMode::State,
        }
}
fn buffer_copy_allowed(list: &List) -> bool {
    public_work_stream(list) || list.kind == Kind::Copy
        || (list.kind == Kind::Direct
            && list.runtime_error != 0
            && (list.direct_mode == DirectMode::BufferCopy
                || (list.direct_mode == DirectMode::Draw
                    && !list.dispatched
                    && list.pipeline.is_none()
                    && list.root.is_none()
                    && list.other_root.root.is_none() && list.other_root.cbvs.head==0
                    && list.direct_flags == 0
                    && list.render_target.is_none()
                    && list.depth_target.is_none()
                    && list.clear.is_none()
                    && list.image_transition.is_none()
                    && list.resolve.is_none())))
}
fn select_buffer_copy(list: &mut List) {
    if list.kind == Kind::Direct {
        list.direct_mode = DirectMode::BufferCopy;
    }
}
fn buffer_transactions_ready(list: &List) -> bool {
    if public_work_stream(list) {
        return true;
    }
    let mut next = list.buffer_states.head;
    while next != 0 {
        let state = unsafe { &*(next as *const BufferStateRecording) };
        next = state.next;
        // Earlier points are descriptor snapshots, not the transaction's final state.
        if recorded_buffer_state(
            list.buffer_states.tail,
            state.owner.resource,
            state.owner.resource_cookie,
        ) != Some(state.current)
        {
            continue;
        }
        if state.current != state.owner.initial
            && !(state.owner.initial == 0
                && native_resources::promotable_buffer_state(state.current))
        {
            return false;
        }
    }
    true
}
// A public list can be recorded before its predecessor is submitted (including
// on another recording thread). Creation/submitted state cannot validate its
// first use. The runtime/application owns inter-list state ordering; explicit
// states within this list remain authoritative. Private ABI1 keeps its original
// creation-state transaction policy.
fn buffer_use_state_for(list: &List, resource: usize, cookie: u64, required: u32) -> Option<u32> {
    recorded_buffer_state(list.buffer_states.tail, resource, cookie).or_else(|| {
        (list.runtime_error != 0
            && unsafe {
                native_resources::buffer_has_default_state_locked(
                    list.device,
                    list.device_cookie,
                    resource,
                    cookie,
                )
            })
        .then_some(required)
    })
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ListReference {
    pub storage: usize,
    pub cookie: u64,
}
struct BatchMember {
    next: usize,
    origin: ListOrigin,
    owners: Option<RecordingOwners>,
}
struct ReleasedRecordings {
    first: Option<RecordingOwners>,
    members: usize,
}
fn release_recordings(released: ReleasedRecordings) {
    if let Some(owners) = released.first {
        release_owners(owners);
    }
    let mut next = released.members;
    while next != 0 {
        let member = unsafe { (next as *const BatchMember).read() };
        unsafe {
            ql_dx12_native_recording_free(next as *mut core::ffi::c_void);
        }
        next = member.next;
        if let Some(owners) = member.owners {
            release_owners(owners);
        }
    }
}
struct PendingSubmission {
    batch: usize,
    original_stream: Option<(usize, usize, u32)>,
    origin: ListOrigin,
    owners: RecordingOwners,
    accepted: bool,
    value: u64,
}
unsafe extern "C"{
    fn ql_dx12_fence_mapping_allocation_queued_locked(device:usize,cookie:u64,allocation:u32,queued:u8)->u8;
}
/// Internal no-lock query; the resource owner already holds the policy lock.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_allocation_pending_locked(device:usize,cookie:u64,allocation:u32,queued:u8)->u8{
    u8::from(unsafe{allocation_pending_locked(device,cookie,allocation,queued!=0)})
}
/// Existing pending payloads, including detached recording generations, own
/// every consumed resource until actual completion/drain. Inspect those owners
/// under the policy lock rather than treating CPU recording lifetimes as GPU use.
#[allow(dead_code)]
pub(crate) unsafe fn allocation_pending_locked(device:usize,cookie:u64,allocation:u32,queued:bool)->bool{
    let r=unsafe{&*REGISTRY.0.get()};
    // Reclaim restores an offered allocation for later unsent work. Actual
    // accepted/uncertain payloads below remain authoritative for every call.
    if unsafe{ql_dx12_fence_mapping_allocation_queued_locked(device,cookie,allocation,u8::from(queued))}!=0{return true;}
    let buffer=|token|unsafe{native_resources::token_names_allocation_locked(device,cookie,token,allocation)};
    let image=|token|unsafe{native_images::token_names_allocation_locked(device,cookie,token,allocation)};
    let image_identity=|shape:native_descriptors::SampledImageShape|unsafe{
        native_images::resource_names_allocation_locked(device,cookie,shape.resource,shape.resource_cookie,allocation)
    };
    let cbvs=|bindings:&CbvBindings|{
        let mut next=bindings.head;
        for _ in 0..bindings.count{let node=unsafe{&*(next as *const CbvBindingNode)};next=node.next;
            if node.sampled_slot.as_ref().and_then(|s|s.image).is_some_and(image_identity){return true;}
            if node.range.as_ref().is_some_and(|v|unsafe{v.names_allocation_locked(allocation)}){return true;}
            if !matches!(node.work.kind,6|8|17|23) && node.range.is_none() && buffer(node.work.buffer_token){return true;}
        }false
    };
    let vertices=|bindings:&VertexBindings|{
        let mut next=bindings.head;
        for _ in 0..bindings.count{let node=unsafe{&*(next as *const VertexBindingNode)};next=node.next;
            if node.range.as_ref().is_some_and(|v|unsafe{v.names_allocation_locked(allocation)}){return true;}
        }false
    };
    let owners_use=|owners:&RecordingOwners|{
        let mut next=owners.graphics_stream.head;
        for _ in 0..owners.graphics_stream.count{let node=unsafe{&*(next as *const GraphicsRecording)};next=node.next;let w=&node.work;
            if node.copy.as_ref().is_some_and(|v|unsafe{v.names_allocation_locked(allocation)}) ||
                node.destination_write.as_ref().is_some_and(|v|unsafe{v.names_allocation_locked(allocation)}) ||
                node.texture_upload.as_ref().is_some_and(|v|unsafe{v.names_allocation_locked(allocation)}) ||
                node.index.as_ref().is_some_and(|v|unsafe{v.range.names_allocation_locked(allocation)}) ||
                node.predicate_source.as_ref().is_some_and(|v|unsafe{v.names_allocation_locked(allocation)}) ||
                node.indirect.as_ref().is_some_and(|v|unsafe{v.arguments.names_allocation_locked(allocation)}) ||
                [w.texture.image,w.image_copy.source,w.image_copy.destination,w.image_region.source,w.image_region.destination,
                    w.image_resolve.source,w.image_resolve.destination,w.image_blit.source,w.image_blit.destination].into_iter().any(image) ||
                node.target.iter().chain(node.extra_targets.iter().flatten()).chain(node.depth.iter()).any(|v|unsafe{v.names_allocation_locked(allocation)}) ||
                node.image_clear.as_ref().is_some_and(|v|unsafe{v.image().names_allocation_locked(allocation)}) ||
                node.stream_output.iter().flatten().any(|v|unsafe{v.data.names_allocation_locked(allocation)||v.counter.names_allocation_locked(allocation)}) ||
                vertices(&node.vertices) || cbvs(&node.cbvs){return true;}
        }
        if owners.graphics_stream.count!=0{return false;}
        if owners.copy.iter().chain(owners.extra_copies.iter().flatten()).any(|c|unsafe{c.names_allocation_locked(allocation)}) ||
            owners.index_binding.as_ref().is_some_and(|i|unsafe{i.range.names_allocation_locked(allocation)}) || vertices(&owners.vertex_bindings) || cbvs(&owners.cbv_bindings) ||
            owners.render_target.iter().chain(owners.extra_render_targets.iter().flatten()).chain(owners.depth_target.iter()).any(|v|unsafe{v.names_allocation_locked(allocation)}) ||
            owners.clear.as_ref().is_some_and(|c|unsafe{c.target.names_allocation_locked(allocation)}) ||
            owners.resolve.as_ref().is_some_and(|v|unsafe{v.source.names_allocation_locked(allocation)||v.destination.names_allocation_locked(allocation)}){return true;}
        owners.image_transition.iter().chain(owners.image_copy_peer.iter()).any(|v|image(v.image.token()) ||
            v.readback.as_ref().is_some_and(|b|unsafe{b.buffer.names_allocation_locked(allocation)}) || v.upload.as_ref().is_some_and(|b|unsafe{b.buffer.names_allocation_locked(allocation)}))
    };
    r.queues.iter().filter(|q|q.state!=State::Vacant && q.device==device && q.device_cookie==cookie).any(|q|{
        // Hydration/completion may temporarily mutate an otherwise retained
        // payload outside the lock. Retry while that short operation owns it.
        if q.operating{return true;}
        let Some(pending)=q.pending.as_ref()else{return false;};
        if owners_use(&pending.owners){return true;}
        let mut next=pending.batch;
        while next!=0{let member=unsafe{&*(next as *const BatchMember)};next=member.next;
            if member.owners.as_ref().is_some_and(&owners_use){return true;}
        }false
    })
}
fn take_owners(list: &mut List) -> RecordingOwners {
    RecordingOwners {
        bundle_commands:core::mem::replace(&mut list.bundle_commands,bundles::Tape::EMPTY),
        bundle_uses:core::mem::take(&mut list.bundle_uses),
        allocator: list.allocator.take(),
        copy: list.copy.take(),
        extra_copies: core::mem::replace(
            &mut list.extra_copies,
            [const { None }; COPY_EXTRA_LIMIT],
        ),
        sampled_states: core::mem::take(&mut list.sampled_states),
        buffer_states:core::mem::take(&mut list.buffer_states),
        split_ledger: core::mem::take(&mut list.split_ledger),
        pipeline: list.pipeline.take(),
        root: list.root.take(),
        root_values: core::mem::replace(&mut list.root_values, [0; 64]),
        root_stage: core::mem::replace(&mut list.root_stage, Kind::Copy),
        other_root: core::mem::take(&mut list.other_root),
        cbv_bindings: core::mem::take(&mut list.cbv_bindings),
        shader_heaps: core::mem::take(&mut list.shader_heaps),
        table_handles: core::mem::replace(&mut list.table_handles, [0; 64]),
        dispatched: core::mem::take(&mut list.dispatched),
        direct_state: core::mem::take(&mut list.direct_state),
        raster_arrays:core::mem::take(&mut list.raster_arrays),
        draw_arguments: core::mem::take(&mut list.draw_arguments),
        index_binding: list.index_binding.take(),
        so_views:core::mem::take(&mut list.so_views),
        vertex_bindings: core::mem::take(&mut list.vertex_bindings),
        indexed_arguments: list.indexed_arguments.take(),
        dispatch_arguments: core::mem::take(&mut list.dispatch_arguments),
        graphics_stream: core::mem::take(&mut list.graphics_stream),
        active_queries: core::mem::replace(&mut list.active_queries, 0),
        blend_constants: core::mem::take(&mut list.blend_constants),
        direct_flags: core::mem::take(&mut list.direct_flags),
        direct_topology: core::mem::take(&mut list.direct_topology),
        render_target: list.render_target.take(),
        extra_render_targets: core::mem::replace(
            &mut list.extra_render_targets,
            [const { None }; 7],
        ),
        depth_target: list.depth_target.take(),
        clear: list.clear.take(),
        image_transition: list.image_transition.take(),
        image_copy_peer: list.image_copy_peer.take(),
        image_copy_recorded: core::mem::take(&mut list.image_copy_recorded),
        resolve: list.resolve.take(),
    }
}
fn restore_owners(list: &mut List, owners: RecordingOwners) {
    assert!(
        list.allocator.is_none()
            && list.copy.is_none()
            && list.extra_copies.iter().all(Option::is_none)
            && list.buffer_states.head==0
            && list.sampled_states.head==0
            && list.split_ledger == 0
            && list.graphics_stream.head == 0
            && list.active_queries == 0
            && list.index_binding.is_none()
            && list.vertex_bindings.head == 0
            && list.pipeline.is_none()
            && list.root.is_none()
            && list.other_root.root.is_none() && list.other_root.cbvs.head==0
            && list.shader_heaps.iter().all(Option::is_none)
            && list.render_target.is_none()
            && list.extra_render_targets.iter().all(Option::is_none)
            && list.depth_target.is_none()
            && list.clear.is_none()
            && list.image_transition.is_none()
            && list.image_copy_peer.is_none()
            && list.resolve.is_none(),
        "origin list has no duplicate recording owners"
    );
    list.bundle_commands=owners.bundle_commands;list.bundle_uses=owners.bundle_uses;
    list.allocator = owners.allocator;
    list.copy = owners.copy;
    list.extra_copies = owners.extra_copies;
    list.buffer_states = owners.buffer_states;
    list.sampled_states = owners.sampled_states;
    list.split_ledger = owners.split_ledger;
    list.pipeline = owners.pipeline;
    list.root = owners.root;
    list.root_values = owners.root_values;
    list.root_stage = owners.root_stage;
    list.other_root = owners.other_root;
    list.cbv_bindings = owners.cbv_bindings;
    list.shader_heaps = owners.shader_heaps;
    list.table_handles = owners.table_handles;
    list.dispatched = owners.dispatched;
    list.direct_state = owners.direct_state;
    list.raster_arrays=owners.raster_arrays;
    list.draw_arguments = owners.draw_arguments;
    list.index_binding = owners.index_binding;
    list.so_views=owners.so_views;
    list.vertex_bindings = owners.vertex_bindings;
    list.indexed_arguments = owners.indexed_arguments;
    list.dispatch_arguments = owners.dispatch_arguments;
    list.graphics_stream = owners.graphics_stream;
    list.active_queries = owners.active_queries;
    list.blend_constants = owners.blend_constants;
    list.direct_flags = owners.direct_flags;
    list.direct_topology = owners.direct_topology;
    list.render_target = owners.render_target;
    list.extra_render_targets = owners.extra_render_targets;
    list.depth_target = owners.depth_target;
    list.clear = owners.clear;
    list.image_transition = owners.image_transition;
    list.image_copy_peer = owners.image_copy_peer;
    list.image_copy_recorded = owners.image_copy_recorded;
    list.resolve = owners.resolve;
}
fn release_owners(owners: RecordingOwners) {
    bundles::release(owners.bundle_commands,owners.bundle_uses);
    for heap in owners.shader_heaps.into_iter().flatten() {
        native_descriptors::release_shader_heap(heap);
    }
    release_cbv_bindings(owners.cbv_bindings);
    release_cbv_bindings(owners.other_root.cbvs);
    if let Some(root)=owners.other_root.root { native_shaders::release_empty_root_binding(root); }
    release_vertex_bindings(owners.vertex_bindings);
    release_graphics_stream(owners.graphics_stream);
    if let Some(binding) = owners.index_binding {
        native_resources::release_buffer_range(binding.range);
    }
    if let Some(peer) = owners.image_copy_peer {
        assert!(peer.upload.is_none() && peer.readback.is_none());
        native_images::release_initialized_image(peer.image);
    }
    release_image_states(owners.sampled_states);
    release_buffer_states(owners.buffer_states);
    release_split_ledger(owners.split_ledger);
    for copy in owners.extra_copies.into_iter().flatten() {
        native_resources::release_copy(copy);
    }
    if let Some(resolve) = owners.resolve {
        native_images::release_initialized_image(resolve.source);
        native_images::release_initialized_image(resolve.destination);
    }
    if let Some(copy) = owners.copy {
        native_resources::release_copy(copy);
    }
    if let Some(pipeline) = owners.pipeline {
        pipeline.release();
    }
    if let Some(root) = owners.root {
        native_shaders::release_empty_root_binding(root);
    }
    if let Some(target) = owners.depth_target {
        native_descriptors::release_rtv(target);
    }
    release_extra_targets(owners.extra_render_targets);
    if let Some(target) = owners.render_target {
        native_descriptors::release_rtv(target);
    }
    if let Some(clear) = owners.clear {
        native_descriptors::release_rtv(clear.target);
    }
    if let Some(transition) = owners.image_transition {
        if let Some(readback) = transition.readback {
            native_resources::release_readback(readback.buffer);
        }
        if let Some(upload) = transition.upload {
            native_resources::release_upload(upload.buffer);
        }
        native_images::release_initialized_image(transition.image);
    }
    if let Some(allocator) = owners.allocator {
        native_objects::release_command_allocator(allocator);
    }
}
fn origin_matches(registry: &Registry, origin: ListOrigin) -> bool {
    let list = &registry.lists[origin.index];
    list.state == State::Live
        && list.storage == origin.storage
        && list.cookie == origin.cookie
        && list.generation == origin.generation
}
struct Queue {
    managed_fences: bool,
    public_queue: bool,
    runtime_detached: bool,
    presentation_references: u32,
    state: State,
    kind: Kind,
    operating: bool,
    device: usize,
    device_cookie: u64,
    storage: usize,
    cookie: u64,
    claim: u64,
    adapter: usize,
    wddm_owner: usize,
    pending: Option<PendingSubmission>,
    fault: i32,
    has_submission: bool,
}
impl Queue {
    const fn vacant() -> Self {
        Self {
            managed_fences: false,
            public_queue: false,
            runtime_detached: false,
            presentation_references: 0,
            state: State::Vacant,
            kind: Kind::Copy,
            operating: false,
            device: 0,
            device_cookie: 0,
            storage: 0,
            cookie: 0,
            claim: 0,
            adapter: 0,
            wddm_owner: 0,
            pending: None,
            fault: 0,
            has_submission: false,
        }
    }
}
struct Registry {
    lists: [List; CAPACITY],
    queues: [Queue; CAPACITY],
    next_generation: u64,
    mapping_queue:Option<(usize,u64)>,
}
impl Registry {
    const fn new() -> Self {
        Self {
            lists: [const { List::vacant() }; CAPACITY],
            queues: [const { Queue::vacant() }; CAPACITY],
            next_generation: 1,
            mapping_queue:None,
        }
    }
    fn list(&self, storage: usize, cookie: u64) -> Option<usize> {
        self.lists.iter().position(|slot| {
            slot.state == State::Live && slot.storage == storage && slot.cookie == cookie
        })
    }
    fn queue(&self, storage: usize, cookie: u64) -> Option<usize> {
        self.queues.iter().position(|slot| {
            slot.state == State::Live && slot.storage == storage && slot.cookie == cookie
        })
    }
    fn queue_for_retirement(&self, storage: usize, cookie: u64) -> Option<usize> {
        self.queues.iter().position(|slot| {
            matches!(slot.state, State::Live | State::Retiring)
                && slot.storage == storage
                && slot.cookie == cookie
        })
    }
}
struct Shared(UnsafeCell<Registry>);
// All registries use the common policy lock. Never call a second registry,
// backend operation or runtime callback while holding it.
unsafe impl Sync for Shared {}
static REGISTRY: Shared = Shared(UnsafeCell::new(Registry::new()));
fn with_registry<T>(operation: impl FnOnce(&mut Registry) -> T) -> T {
    unsafe {
        ql_dx12_policy_lock();
        let result = operation(&mut *REGISTRY.0.get());
        ql_dx12_policy_unlock();
        result
    }
}
fn release_claim(claim: u64) {
    assert!(
        native_objects::ql_dx12_native_external_child_release(claim) >= 0,
        "native command object owns child claim"
    );
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_queue_create(device:usize,device_cookie:u64,storage:usize,runtime_queue:usize,flags:u32,output:*mut u64)->i32 {
    unsafe{create_queue(device,device_cookie,storage,runtime_queue,flags,output,false)}
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_runtime_queue_create(device:usize,device_cookie:u64,storage:usize,runtime_queue:usize,flags:u32,output:*mut u64)->i32 {
    unsafe{create_queue(device,device_cookie,storage,runtime_queue,flags,output,true)}
}
unsafe fn create_queue(device:usize,device_cookie:u64,storage:usize,runtime_queue:usize,flags:u32,output:*mut u64,public_queue:bool)->i32 {
    if output.is_null() || runtime_queue == 0 {
        return INVALID;
    }
    let kind = match flags {
        native_objects::QUEUE_FLAG_COPY => Kind::Copy,
        native_objects::QUEUE_FLAG_COMPUTE => Kind::Compute,
        native_objects::QUEUE_FLAG_3D => Kind::Direct,
        _ => return INVALID,
    };
    collect_detached_queues(device,device_cookie);
    let callbacks = match native_objects::wddm_queue_callbacks(device, device_cookie) {
        Ok(callbacks) => callbacks,
        Err(status) => return status,
    };
    let (claim, adapter, cookie) =
        match native_objects::claim_one(device, device_cookie, storage, KIND_COMMAND_QUEUE) {
            Ok(claim) => claim,
            Err(status) => return status,
        };
    let index = with_registry(|registry| {
        if registry.queues.iter().any(|slot| {
            slot.state != State::Vacant && slot.adapter == adapter && !slot.managed_fences && !slot.runtime_detached && (!public_queue || !slot.public_queue)
        }) {
            return Err(BUSY);
        }
        let index = registry
            .queues
            .iter()
            .position(|slot| slot.state == State::Vacant)
            .ok_or(NO_MEMORY)?;
        registry.queues[index] = Queue {
            state: State::Creating,
            public_queue,
            kind,
            adapter,
            ..Queue::vacant()
        };
        Ok(index)
    });
    let index = match index {
        Ok(index) => index,
        Err(status) => {
            release_claim(claim);
            return status;
        }
    };
    let mut status = unsafe { ql_dx12_native_queue_prepare(adapter) };
    if status >= 0 {
        status = native_objects::ql_dx12_native_external_child_publish(claim);
    }
    // The WDK shim pins the runtime device until it publishes the cookie.
    // Acquire the context last so success has an infallible commit, even if
    // the runtime reports device loss during its callback.
    let mut wddm_owner = 0;
    if status >= 0 {
        if let Some(callbacks) = callbacks {
            // Reuse the device's captured optional CPU wait without changing
            // the frozen queue callback frame or its legacy create contract.
            let wait_cpu = if callbacks.submit.submit_command==0 { 0 } else {
                match native_objects::wddm_resource_callbacks(device, device_cookie) {
                    Ok(Some((runtime, resources))) if runtime == callbacks.submit.runtime_device => resources.wait_cpu,
                    Ok(Some(_)) => { status = INVALID; 0 },
                    Ok(None) => 0,
                    Err(error) => { status = error; 0 },
                }
            };
            if status >= 0 {
                status = unsafe { ql_dx12_wddm_context_create_with_wait(&callbacks, wait_cpu, runtime_queue, adapter, &mut wddm_owner) };
            }
        }
    }
    if status < 0 {
        with_registry(|registry| registry.queues[index] = Queue::vacant());
        release_claim(claim);
        return status;
    }
    with_registry(|registry| {
        registry.queues[index] = Queue {
            state: State::Live,
            public_queue,
            kind,
            device,
            device_cookie,
            storage,
            cookie,
            claim,
            adapter,
            wddm_owner,
            ..Queue::vacant()
        }
    });
    unsafe { output.write(cookie) };
    0
}

unsafe fn create_list(
    device: usize,
    device_cookie: u64,
    storage: usize,
    allocator: usize,
    allocator_cookie: u64,
    kind: Kind,
    direct_mode: DirectMode,
    bundle:bool,
    output: *mut u64,
) -> i32 {
    if output.is_null() {
        return INVALID;
    }
    let (claim, _, cookie) =
        match native_objects::claim_one(device, device_cookie, storage, KIND_COMMAND_LIST) {
            Ok(claim) => claim,
            Err(status) => return status,
        };
    let retained = if bundle{native_objects::retain_bundle_allocator(device,device_cookie,allocator,allocator_cookie)}else{match kind {
        Kind::Copy => native_objects::retain_copy_allocator(
            device,
            device_cookie,
            allocator,
            allocator_cookie,
        ),
        Kind::Compute => native_objects::retain_compute_allocator(
            device,
            device_cookie,
            allocator,
            allocator_cookie,
        ),
        Kind::Direct => native_objects::retain_direct_allocator(
            device,
            device_cookie,
            allocator,
            allocator_cookie,
        ),
    }};
    let allocator = match retained {
        Ok(allocator) => allocator,
        Err(status) => {
            release_claim(claim);
            return status;
        }
    };
    let recording = match native_objects::begin_allocator_recording(&allocator) {
        Ok(recording) => recording,
        Err(status) => {
            native_objects::release_command_allocator(allocator);
            release_claim(claim);
            return status;
        }
    };
    let index = with_registry(|registry| {
        let index = registry
            .lists
            .iter()
            .position(|slot| slot.state == State::Vacant)?;
        let generation = registry.next_generation;
        registry.next_generation = generation.checked_add(1)?;
        registry.lists[index].state = State::Creating;
        Some((index, generation))
    });
    let Some((index, generation)) = index else {
        native_objects::end_allocator_recording(recording);
        native_objects::release_command_allocator(allocator);
        release_claim(claim);
        return NO_MEMORY;
    };
    let status = native_objects::ql_dx12_native_external_child_publish(claim);
    if status < 0 {
        with_registry(|registry| registry.lists[index] = List::vacant());
        native_objects::end_allocator_recording(recording);
        native_objects::release_command_allocator(allocator);
        release_claim(claim);
        return status;
    }
    with_registry(|registry| {
        registry.lists[index] = List {
            state: State::Live,
            bundle,
            kind,
            direct_mode,
            device,
            device_cookie,
            storage,
            cookie,
            claim,
            allocator: Some(allocator),
            recording: Some(recording),
            generation,
            ..List::vacant()
        }
    });
    unsafe { output.write(cookie) };
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_copy_list_poison(storage: usize, cookie: u64) {
    with_registry(|registry| {
        if let Some(index) = registry.list(storage, cookie) {
            let slot = &mut registry.lists[index];
            if !slot.operating && !matches!(slot.phase, Phase::Pending | Phase::Complete) {
                slot.phase = Phase::Invalid;
            }
        }
    });
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_copy_record(
    storage: usize,
    cookie: u64,
    source: usize,
    source_cookie: u64,
    destination: usize,
    destination_cookie: u64,
    source_offset: u64,
    destination_offset: u64,
    bytes: u64,
) -> i32 {
    record_buffer_copy(
        storage,
        cookie,
        source,
        source_cookie,
        destination,
        destination_cookie,
        source_offset,
        destination_offset,
        bytes,
        false,
    )
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_resource_copy_record(
    storage: usize,
    cookie: u64,
    source: usize,
    source_cookie: u64,
    destination: usize,
    destination_cookie: u64,
) -> i32 {
    let image_copy = with_registry(|registry| {
        registry
            .list(storage, cookie)
            .is_some_and(|index| registry.lists[index].direct_mode == DirectMode::ImageCopy)
    });
    let direct_images=!image_copy && native_images::ql_dx12_native_is_image_resource(source,source_cookie)!=0 && native_images::ql_dx12_native_is_image_resource(destination,destination_cookie)!=0;
    if direct_images && with_registry(|r|r.list(storage,cookie).is_some_and(|i|public_work_stream(&r.lists[i]))){
        return record_shared_image_copy(storage,cookie,source,source_cookie,destination,destination_cookie);
    }
    if direct_images {if let Err(status)=prepare_initial_whole_image_copy(storage,cookie,source,source_cookie,destination,destination_cookie){return status;}}
    if image_copy || direct_images {
        return record_image_copy(
            storage,
            cookie,
            source,
            source_cookie,
            destination,
            destination_cookie,
        );
    }
    record_buffer_copy(
        storage,
        cookie,
        source,
        source_cookie,
        destination,
        destination_cookie,
        0,
        0,
        0,
        true,
    )
}
fn record_buffer_copy(
    storage: usize,
    cookie: u64,
    source: usize,
    source_cookie: u64,
    destination: usize,
    destination_cookie: u64,
    source_offset: u64,
    destination_offset: u64,
    bytes: u64,
    whole_resource: bool,
) -> i32 {
    let owned = with_registry(|registry| {
        let index = registry.list(storage, cookie).ok_or(INVALID)?;
        let list = &mut registry.lists[index];
        if list.operating {
            return Err(BUSY);
        }
        if !buffer_copy_allowed(list)
            || list.phase != Phase::Recording
            || (list.copy.is_some() && list.runtime_error == 0)
        {
            if !matches!(list.phase, Phase::Pending | Phase::Complete) {
                list.phase = Phase::Invalid;
            }
            return Err(INVALID);
        }
        let target = if public_work_stream(list) {
            if list.graphics_stream.count == u32::MAX {
                return Err(NO_MEMORY);
            }
            None
        } else if list.copy.is_none() {
            Some(0)
        } else {
            match list.extra_copies.iter().position(Option::is_none) {
                Some(slot) => Some(slot + 1),
                None => {
                    list.phase = Phase::Invalid;
                    return Err(NO_MEMORY);
                }
            }
        };
        let source_state = buffer_use_state_for(list,source,source_cookie,native_resources::COPY_SOURCE);
        let destination_state = buffer_use_state_for(list,destination,destination_cookie,native_resources::COPY_DEST);
        list.operating = true;
        Ok((
            index,
            list.device,
            list.device_cookie,
            target,
            list.runtime_error != 0,
            source_state,
            destination_state,
        ))
    });
    let (index, device, device_cookie, target, unified, source_state, destination_state) =
        match owned {
            Ok(owned) => owned,
            Err(status) => return status,
        };
    let copy = match native_resources::retain_copy(
        device,
        device_cookie,
        source,
        source_cookie,
        destination,
        destination_cookie,
        source_offset,
        destination_offset,
        bytes,
        unified,
        whole_resource,
        source_state,
        destination_state,
    ) {
        Ok(copy) => copy,
        Err(status) => {
            binding_failed(index);
            return status;
        }
    };
    let mut candidate = Some(copy);
    let mut node = core::ptr::null_mut::<GraphicsRecording>();
    if target.is_none() {
        let copy = candidate.take().unwrap();
        let work = GraphicsWork {
            kind: BUFFER_COPY,
            copy: BufferCopyWork {
                source: copy.source_token,
                destination: copy.destination_token,
                source_offset: copy.source_offset,
                destination_offset: copy.destination_offset,
                bytes: copy.bytes,
                ..BufferCopyWork::default()
            },
            ..GraphicsWork::default()
        };
        let command = GraphicsRecording {
            next: 0,active_query_next:0,
            pipeline: None,
            root: None,
            target: None,
            extra_targets: [const { None }; 7],
            depth: None,
            index: None,
            work,
            query: None,
            destination_write: None,
            image_clear: None,
            copy: Some(copy),
            texture_upload:None,image_state:0,copy_source_image:None,predicate_source:None,
            indirect: None,
            stream_output: [const { None }; 4],
            vertices: VertexBindings::new(),
            cbvs: CbvBindings::new(),
        };
        node =
            unsafe { ql_dx12_native_recording_allocate(core::mem::size_of::<GraphicsRecording>()) }
                as *mut GraphicsRecording;
        if node.is_null() {
            release_graphics_recording(command);
            binding_failed(index);
            return NO_MEMORY;
        }
        unsafe {
            node.write(command);
        }
    }
    let committed = native_objects::with_device_admission(device, device_cookie, || {
        // The exact list stays Operating across unlocked typed resource pinning.
        // Fault admission and publication share the common policy lock.
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let list = &mut registry.lists[index];
        assert!(list.cookie == cookie && list.operating && list.phase == Phase::Recording);
        if let Some(target) = target {
            select_buffer_copy(list);
            if target == 0 {
                list.copy = candidate.take();
            } else {
                list.extra_copies[target - 1] = candidate.take();
            }
        } else {
            list.graphics_stream.append(node as usize);
            list.dispatched = true;
        }
        list.operating = false;
        Ok(())
    });
    match committed {
        Ok(()) => 0,
        Err(status) => {
            if let Some(copy) = candidate {
                native_resources::release_copy(copy);
            } else {
                release_graphics_recording(unsafe { node.read() });
                unsafe {
                    ql_dx12_native_recording_free(node.cast());
                }
            }
            binding_failed(index);
            status
        }
    }
}
/// Install immutable runtime identity before the shim publishes the list cookie.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_list_set_runtime(
    storage: usize,
    cookie: u64,
    runtime: usize,
    callback: usize,
) {
    with_registry(|registry| {
        let index = registry
            .list(storage, cookie)
            .expect("new command list has unpublished storage");
        let list = &mut registry.lists[index];
        list.runtime_list = runtime;
        list.runtime_error = callback;
        if callback!=0 && list.kind==Kind::Direct{list.raster_arrays.enabled=1;list.direct_flags|=DIRECT_VIEWPORT_SET|DIRECT_SCISSOR_SET;}
    });
}

/// Snapshot recorded callback values while the shim holds a device lease.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_list_runtime_error(
    storage: usize,
    cookie: u64,
    runtime: *mut usize,
) -> usize {
    with_registry(|registry| {
        let Some(index) = registry.list(storage, cookie) else {
            return 0;
        };
        let list = &registry.lists[index];
        unsafe { runtime.write(list.runtime_list) };
        list.runtime_error
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_list_queue_flags(storage: usize, cookie: u64) -> u32 {
    with_registry(|registry| {
        registry
            .list(storage, cookie)
            .map_or(0, |index| match registry.lists[index].kind {
                Kind::Copy => native_objects::QUEUE_FLAG_COPY,
                Kind::Compute => native_objects::QUEUE_FLAG_COMPUTE,
                Kind::Direct => native_objects::QUEUE_FLAG_3D,
            })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_copy_close(storage: usize, cookie: u64) -> i32 {
    let device = with_registry(|registry| {
        let index = registry.list(storage, cookie).ok_or(INVALID)?;
        Ok((
            registry.lists[index].device,
            registry.lists[index].device_cookie,
        ))
    });
    let (device, device_cookie) = match device {
        Ok(device) => device,
        Err(status) => return status,
    };
    let closed = native_objects::with_device_admission(device, device_cookie, || {
        // The same policy lock protects native loss admission and command state.
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let index = registry.list(storage, cookie).ok_or(INVALID)?;
        let list = &mut registry.lists[index];
        if list.operating {
            return Err(BUSY);
        }
        // Genuine unified R0 lists start in draw mode. An OM-only recording
        // without barriers or mixed stream commands still has a valid
        // LOAD-preserving target operation without a draw.
        if list.kind == Kind::Direct
            && list.direct_mode == DirectMode::Draw
            && list.runtime_error != 0
            && !list.dispatched
            && list.graphics_stream.count == 0
            && list.buffer_states.head == 0
            && list.sampled_states.head == 0
            && list.split_ledger == 0
            && list.render_target.as_ref().is_some_and(|target|!target.is_null())
        {
            list.direct_mode = DirectMode::RenderTarget;
        }
        if !buffer_transactions_ready(list) {
            return Err(INVALID);
        }
        let recorded = list.bundle || empty_recording(list) || match list.kind {
            _ if public_work_stream(list) && list.graphics_stream.count!=0 => buffer_transactions_ready(list) && list.active_queries == 0,
            Kind::Copy if !matches!(list.direct_mode,DirectMode::ImageCopy|DirectMode::ImageTransition|DirectMode::ImageReadback|DirectMode::ImageUpload) => list.copy.is_some() && buffer_transactions_ready(list),
            Kind::Direct if list.direct_mode == DirectMode::BufferCopy => {
                list.copy.is_some() && buffer_transactions_ready(list)
            }
            Kind::Compute => list.dispatched,
            Kind::Copy | Kind::Direct if list.direct_mode == DirectMode::ImageCopy => image_copy_closed(list),
            Kind::Direct if list.direct_mode == DirectMode::RenderTarget => {
                list.resolve.is_some() || render_target_work(list).is_some()
            }
            Kind::Copy | Kind::Direct
                if matches!(
                    list.direct_mode,
                    DirectMode::ImageTransition
                        | DirectMode::ImageReadback
                        | DirectMode::ImageUpload
                ) =>
            {
                list.image_transition.as_ref().is_some_and(|transition| {
                    transition.ready(list.runtime_error!=0)
                        && (list.runtime_error!=0 || list.direct_mode != DirectMode::ImageReadback
                            || transition.readback.is_some())
                        && (list.runtime_error!=0 || list.direct_mode != DirectMode::ImageUpload
                            || transition.upload.is_some())
                })
            }
            Kind::Direct if list.direct_mode == DirectMode::Draw && list.runtime_error != 0 => {
                list.graphics_stream.count != 0 && list.active_queries == 0
            }
            Kind::Direct => {
                (list.direct_mode != DirectMode::Draw
                    || (list.dispatched && list.render_target.is_some()))
                    && list.direct_flags == DIRECT_COMPLETE_STATE
                    && (list.raster_arrays.enabled!=0 || list.direct_state.supported())
                    && list.pipeline.as_ref().zip(list.root.as_ref()).is_some_and(
                        |(pipeline, root)| {
                            pipeline.kind() == Kind::Direct
                                && pipeline.root_identity() == root.identity()
                        },
                    )
            }

            Kind::Copy => false,
        };
        if list.phase != Phase::Recording || !recorded {
            if list.phase != Phase::Pending {
                list.phase = Phase::Invalid;
            }
            return Err(INVALID);
        }
        list.phase = Phase::Closed;
        list.operating = true;
        Ok((
            index,
            list.recording
                .take()
                .expect("recording list owns allocator association"),
        ))
    });
    let (index, recording) = match closed {
        Ok(closed) => closed,
        Err(status) => return status,
    };
    native_objects::end_allocator_recording(recording);
    with_registry(|registry| {
        registry.lists[index].operating = false;
    });
    0
}

fn valid_result(result: TransferResult) -> bool {
    result.attempted <= 1
        && result.accepted <= result.attempted
        && result.drain_complete <= 1
        && result.reserved == 0
        && (result.accepted == 0 || result.submitted != 0)
        && result.completed <= result.submitted
}
fn accept_resource_uses(index: usize, result: TransferResult) {
    if !valid_result(result) || result.attempted != 1 || result.accepted != 1 {
        return;
    }
    with_registry(|r| {
        let q = &r.queues[index];
        let Some(p) = q.pending.as_ref() else { return; };
        let device=q.device;let cookie=q.device_cookie;
        let accept=|token|unsafe{native_resources::accept_buffer_use_locked(device,cookie,token)};
        let bindings=|bindings:&CbvBindings|{
            let mut next=bindings.head;
            while next!=0{
                let view=unsafe{&*(next as *const CbvBindingNode)};next=view.next;
                if view.work.kind!=23{accept(view.work.buffer_token);}
                if let Some(image)=view.sampled_slot.as_ref().and_then(|s|s.image){
                    unsafe{native_images::accept_simultaneous_image_use_locked(device,cookie,image.resource,image.resource_cookie);}
                }
            }
        };
        let vertices=|bindings:&VertexBindings|{
            let mut next=bindings.head;
            while next!=0{let view=unsafe{&*(next as *const VertexBindingNode)};next=view.next;accept(view.work.buffer_token);}
        };
        let uses=|owners:&RecordingOwners|{
            let mut next=owners.buffer_states.head;
            while next!=0{let state=unsafe{&*(next as *const BufferStateRecording)};next=state.next;unsafe{native_resources::accept_buffer_state_locked(&state.owner);}}
            let mut next=owners.graphics_stream.head;
            while next!=0{
                let record=unsafe{&*(next as *const GraphicsRecording)};next=record.next;let w=&record.work;
                if let Some(copy)=&record.copy{unsafe{native_resources::accept_copy_use_locked(copy);}}
                if let Some(image)=record.copy_source_image.as_ref(){unsafe{
                    if q.kind==Kind::Copy{image.commit_logical_state_locked(0);}
                    image.accept_simultaneous_use_locked();
                }}
                for target in record.target.iter().chain(record.extra_targets.iter().flatten()).chain(record.depth.iter()){
                    unsafe{target.accept_simultaneous_use_locked(device,cookie);}
                }
                if let Some(clear)=&record.image_clear{unsafe{clear.image().accept_simultaneous_use_locked();}}
                for token in [w.copy.source,w.copy.destination,w.texture.buffer,w.fill.buffer,w.query.buffer,w.indexed.buffer_token,w.indirect.buffer_token]{accept(token);}
                for stream in &w.stream_output{accept(stream.buffer_token);accept(stream.counter_token);}
                vertices(&record.vertices);bindings(&record.cbvs);
            }
            for state in owners.image_transition.iter().chain(owners.image_copy_peer.iter()){
                unsafe{state.image.accept_simultaneous_use_locked();}
            }
            if owners.graphics_stream.count==0 && owners.dispatched{
                if owners.pipeline.is_some(){
                    bindings(&owners.cbv_bindings);vertices(&owners.vertex_bindings);
                    for target in owners.render_target.iter().chain(owners.extra_render_targets.iter().flatten()).chain(owners.depth_target.iter()){
                        unsafe{target.accept_simultaneous_use_locked(device,cookie);}
                    }
                }
                if let Some(clear)=&owners.clear{unsafe{clear.target.accept_simultaneous_use_locked(device,cookie);}}
                if let Some(resolve)=&owners.resolve{unsafe{resolve.source.accept_simultaneous_use_locked();resolve.destination.accept_simultaneous_use_locked();}}
            }
        };
        uses(&p.owners);
        let mut member=p.batch;
        while member!=0{let item=unsafe{&*(member as *const BatchMember)};member=item.next;uses(item.owners.as_ref().unwrap());}
    });
}

fn observe(
    registry: &mut Registry,
    queue: usize,
    result: TransferResult,
    status: i32,
    attempted_call: bool,
) -> Option<ReleasedRecordings> {
    let origin = registry.queues[queue]
        .pending
        .as_ref()
        .map(|pending| pending.origin);
    registry.queues[queue].operating = false;
    if attempted_call {
        if let Some(origin) = origin {
            if origin_matches(registry, origin) {
                registry.lists[origin.index].operating = false;
            }
        }
    }
    if attempted_call {
        if let Some(p) = registry.queues[queue].pending.as_ref() {
            let mut next = p.batch;
            while next != 0 {
                let member = unsafe { &*(next as *const BatchMember) };
                next = member.next;
                if origin_matches(registry, member.origin) {
                    registry.lists[member.origin.index].operating = false;
                }
            }
        }
    }
    let slot = &mut registry.queues[queue];
    let valid = valid_result(result);
    if status < 0
        && slot.fault >= 0
        && (result.attempted != 0 || (!attempted_call && status != BUSY))
    {
        slot.fault = status;
    }
    if !valid {
        if slot.fault >= 0 {
            slot.fault = FAIL;
        }
        return None;
    }
    if attempted_call && result.attempted != 0 {
        slot.has_submission = true;
        if let Some(pending) = slot.pending.as_mut() {
            pending.accepted = result.accepted == 1;
            if pending.accepted {
                let mut next = pending.owners.sampled_states.head;
                while next != 0 {
                    let state = unsafe { &*(next as *const SampledStateRecording) };
                    next = state.next;
                    unsafe {
                        state.image.commit_subresource_state_locked(
                            state.subresource,
                            if slot.kind == Kind::Copy {
                                0
                            } else {
                                state.current
                            },
                        );
                    }
                }
                for state in pending
                    .owners
                    .image_transition
                    .iter()
                    .chain(pending.owners.image_copy_peer.iter())
                {
                    unsafe {
                        state.image.commit_subresource_state_locked(
                            state.layer,
                            if slot.kind == Kind::Copy {
                                0
                            } else {
                                state.final_state
                            },
                        );
                    }
                }
                let mut member = pending.batch;
                while member != 0 {
                    let entry = unsafe { &*(member as *const BatchMember) };
                    member = entry.next;
                    let owners = entry.owners.as_ref().unwrap();
                    let mut next = owners.sampled_states.head;
                    while next != 0 {
                        let state = unsafe { &*(next as *const SampledStateRecording) };
                        next = state.next;
                        unsafe {
                            state
                                .image
                                .commit_subresource_state_locked(state.subresource,if slot.kind==Kind::Copy{0}else{state.current});
                        }
                    }
                    for state in owners
                        .image_transition
                        .iter()
                        .chain(owners.image_copy_peer.iter())
                    {
                        unsafe {
                            state.image.commit_subresource_state_locked(
                                state.layer,
                                if slot.kind == Kind::Copy {
                                    0
                                } else {
                                    state.final_state
                                },
                            );
                        }
                    }
                }
            }
            pending.value = if pending.accepted {
                result.submitted
            } else {
                0
            };
        }
    }
    let complete = result.drain_complete != 0
        || (status >= 0
            && slot.pending.as_ref().is_some_and(|pending| {
                pending.accepted && pending.value != 0 && result.completed >= pending.value
            }));
    let no_attempt = attempted_call && result.attempted == 0;
    if !complete && !no_attempt {
        return None;
    }
    let mut pending = slot.pending.take()?;
    if let Some((head, tail, count)) = pending.original_stream {
        if tail != 0 {
            unsafe {
                (*(tail as *mut GraphicsRecording)).next = 0;
            }
        }
        pending.owners.graphics_stream = GraphicsStream { head, tail, count,predicate:0 };
    }
    let phase = if no_attempt {
        Phase::Closed
    } else if status == native_objects::DEVICE_REMOVED {
        Phase::Invalid
    } else {
        Phase::Complete
    };
    let mut next = pending.batch;
    while next != 0 {
        let member = unsafe { &mut *(next as *mut BatchMember) };
        next = member.next;
        let tail = member.owners.as_ref().unwrap().graphics_stream.tail;
        if tail != 0 {
            unsafe {
                (*(tail as *mut GraphicsRecording)).next = 0;
            }
        }
        if origin_matches(registry, member.origin) {
            let list = &mut registry.lists[member.origin.index];
            assert!(!list.operating && list.phase == Phase::Pending);
            restore_owners(list, member.owners.take().unwrap());
            list.phase = phase;
        }
    }
    let first = if origin_matches(registry, pending.origin) {
        let list = &mut registry.lists[pending.origin.index];
        assert!(!list.operating && list.phase == Phase::Pending);
        restore_owners(list, pending.owners);
        list.phase = phase;
        None
    } else {
        Some(pending.owners)
    };
    Some(ReleasedRecordings {
        first,
        members: pending.batch,
    })
}
// State setters without consumed GPU work form a valid genuine empty list.
// Closed resource-state transactions are checked separately by Close/Execute.
fn image_recording_base(list:&List)->bool{list.direct_mode==DirectMode::Draw || (list.kind==Kind::Copy && list.direct_mode==DirectMode::State)}
fn image_queue_states(list:&List,before:u32,after:u32)->bool{
    [before,after].iter().all(|&state|match list.kind{
        Kind::Direct=>true,
        Kind::Compute=>state & !(native_resources::NON_PIXEL_SHADER_RESOURCE|native_resources::COPY_SOURCE|native_resources::COPY_DEST|native_resources::UNORDERED_ACCESS)==0,
        Kind::Copy=>matches!(state,0|native_resources::COPY_SOURCE|native_resources::COPY_DEST),
    })
}
fn empty_recording(list: &List) -> bool {
    list.runtime_error != 0 && list.graphics_stream.count==0
        && match list.kind {
            Kind::Copy => list.copy.is_none() && list.image_transition.is_none(),
            Kind::Compute => !list.dispatched,
            Kind::Direct => {
                list.direct_mode == DirectMode::Draw
                    && list.graphics_stream.count == 0
                    && list.render_target.as_ref().is_none_or(RtvLease::is_null)
            }
        }
}

enum Submission {
    Empty { pool: usize },
    ImageCopy {
        pool: usize,
        source: u64,
        destination: u64,
    },
    Resolve {
        pool: usize,
        source: u64,
        destination: u64,
        source_layer: u32,
        destination_layer: u32,
    },
    ImageTransition {
        pool: usize,
        image_token: u64,
        layer: u32,
        readback: Option<(u64, ImageReadbackFootprint)>,
        upload: Option<(u64, ImageUploadFootprint)>,
    },
    RenderTarget {
        pool: usize,
        binding: usize,
        clear: usize,
        work: RenderTargetWork,
    },
    Copy {
        pool: usize,
        count: u32,
        commands: [TransferCommand; COPY_BATCH_LIMIT],
    },
    Compute {
        pool: usize,
        count: u32,
        pipelines: [usize; COMPUTE_STREAM_LIMIT],
        arguments: [DispatchArguments; COMPUTE_STREAM_LIMIT],
        constants: [RootConstants; COMPUTE_STREAM_LIMIT],
        indirect:[IndirectWork;COMPUTE_STREAM_LIMIT],
    },
    Graphics {
        pool: usize,
        head: usize,
        count: u32,
    },
    Direct {
        pool: usize,
        pipeline: usize,
        target: Option<usize>,
        depth_target: usize,
        state: DirectState,
        draw_arguments: DrawArguments,
        blend_constants: BlendConstants,
        indexed: Option<IndexedWork>,
    },
}
fn buffer_copy_submission(list: &List, adapter: usize, pool: usize) -> Result<Submission, i32> {
    if !buffer_transactions_ready(list) {
        return Err(INVALID);
    }
    let primary = list.copy.as_ref().ok_or(INVALID)?;
    let mut commands = [TransferCommand::default(); COPY_BATCH_LIMIT];
    let mut count = 0;
    for copy in core::iter::once(primary).chain(list.extra_copies.iter().flatten()) {
        if copy.adapter != adapter {
            return Err(INVALID);
        }
        let backing=unsafe{native_resources::resolve_copy_locked(copy)}?;
        commands[count] = TransferCommand {
            version: crate::transfer::VERSION,
            size: core::mem::size_of::<TransferCommand>() as u32,
            source_token: backing.source_token,
            destination_token: backing.destination_token,
            source_offset: backing.source_offset,
            destination_offset: backing.destination_offset,
            byte_size: backing.bytes,
            ..TransferCommand::default()
        };
        count += 1;
    }
    Ok(Submission::Copy {
        pool,
        count: count as u32,
        commands,
    })
}
unsafe extern "C" {
    fn ql_dx12_fence_queue_execute(queue: usize, cookie: u64, list: usize, list_cookie: u64)
    -> i32;
    fn ql_dx12_fence_queue_detach(queue: usize, cookie: u64) -> i32;
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_copy_execute(
    queue: usize,
    queue_cookie: u64,
    list: usize,
    list_cookie: u64,
) -> i32 {
    let managed = with_registry(|registry| {
        registry
            .queue(queue, queue_cookie)
            .is_some_and(|index| registry.queues[index].managed_fences)
    });
    if managed {
        unsafe { ql_dx12_fence_queue_execute(queue, queue_cookie, list, list_cookie) }
    } else {
        execute_immediate(queue, queue_cookie, list, list_cookie, None, None)
    }
}
unsafe extern "C" {
    fn ql_dx12_fence_queue_execute_many(
        queue: usize,
        cookie: u64,
        count: usize,
        refs: *const ListReference,
    ) -> i32;
}
#[repr(C)]
pub struct NativeHistoryMarker { pub runtime_list:u64,pub sequence:u64 }
struct HistoryMarkers { data:usize,count:u32 }
impl Drop for HistoryMarkers {
    fn drop(&mut self){if self.data!=0{unsafe{ql_dx12_native_recording_free(self.data as *mut core::ffi::c_void)}}}
}
impl HistoryMarkers {
    fn capture(registry:&Registry,indices:&[usize],enabled:bool)->Result<Self,i32>{
        let mut count=0u32;
        if enabled{for &index in indices{
            let stream=&registry.lists[index].graphics_stream;let mut node=stream.head;
            for _ in 0..stream.count{let recording=unsafe{&*(node as *const GraphicsRecording)};node=recording.next;if recording.work.kind==HISTORY_MARKER{count=count.checked_add(1).ok_or(NO_MEMORY)?;}}
        }}
        let mut result=Self{data:0,count};if count==0{return Ok(result);}
        let bytes=(count as usize).checked_mul(core::mem::size_of::<NativeHistoryMarker>()).ok_or(NO_MEMORY)?;
        result.data=unsafe{ql_dx12_native_recording_allocate(bytes)} as usize;if result.data==0{return Err(NO_MEMORY);}
        let mut at=0usize;
        for &index in indices{
            let list=&registry.lists[index];let mut node=list.graphics_stream.head;
            for _ in 0..list.graphics_stream.count{
                let recording=unsafe{&*(node as *const GraphicsRecording)};node=recording.next;
                if recording.work.kind==HISTORY_MARKER{
                    let runtime_list=recording.work.query.offset;
                    if runtime_list==0{return Err(INVALID);}
                    unsafe{(result.data as *mut NativeHistoryMarker).add(at).write(NativeHistoryMarker{runtime_list,sequence:recording.work.query.owner})};at+=1;
                }
            }
        }
        Ok(result)
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_execute_many(
    queue: usize,
    cookie: u64,
    count: usize,
    refs: *const ListReference,
) -> i32 {
    if count == 0 {
        return with_registry(|r| match r.queue(queue, cookie) {
            Some(qi) => {
                let q = &r.queues[qi];
                if q.fault < 0 { q.fault } else { 0 }
            }
            None => INVALID,
        });
    }
    if count > CAPACITY || refs.is_null() {
        return INVALID;
    }
    let refs = unsafe { core::slice::from_raw_parts(refs, count) };
    if count == 1 {
        return ql_dx12_native_copy_execute(queue, cookie, refs[0].storage, refs[0].cookie);
    }
    let managed = with_registry(|r| {
        r.queue(queue, cookie)
            .is_some_and(|i| r.queues[i].managed_fences)
    });
    if managed {
        unsafe { ql_dx12_fence_queue_execute_many(queue, cookie, count, refs.as_ptr()) }
    } else {
        execute_immediate(
            queue,
            cookie,
            refs[0].storage,
            refs[0].cookie,
            None,
            Some(refs),
        )
    }
}
// Genuine native lists can execute again after their previous receipt is
// observed complete. Pending/uncertain work is never eligible; private fixed
// bundles preserve their historical close-only execution policy.
fn executable(list: &List) -> bool {
    if list.bundle{return false;}
    list.phase == Phase::Closed || (list.runtime_error != 0 && list.phase == Phase::Complete)
}
fn execute_immediate(
    queue: usize,
    queue_cookie: u64,
    list: usize,
    list_cookie: u64,
    scheduled: Option<u64>,
    batch: Option<&[ListReference]>,
) -> i32 {
    let owned = with_registry(|registry| {
        let qi = registry.queue(queue, queue_cookie).ok_or(INVALID)?;
        let li = registry.list(list, list_cookie).ok_or(INVALID)?;
        let queue = &registry.queues[qi];
        let list = &registry.lists[li];
        if queue.device != list.device
            || queue.device_cookie != list.device_cookie
            || queue.kind != list.kind
        {
            return Err(INVALID);
        }
        if registry.mapping_queue.is_some_and(|(adapter,_)|adapter==queue.adapter){return Err(BUSY);}
        if queue.operating
            || queue.pending.is_some()
            || (list.operating && !(scheduled.is_some() && list.scheduled_owner == queue_cookie))
            || list.phase == Phase::Pending
        {
            return Err(BUSY);
        }
        if queue.fault < 0 {
            return Err(queue.fault);
        }
        if scheduled.is_some_and(|generation| {
            list.generation != generation || list.scheduled_owner != queue_cookie
        }) {
            return Err(INVALID);
        }
        if !executable(list) {
            return Err(INVALID);
        }
        let allocator = list
            .allocator
            .as_ref()
            .expect("closed list retains allocator");
        if allocator.adapter != queue.adapter {
            return Err(INVALID);
        }
        if !buffer_transactions_ready(list) {
            return Err(INVALID);
        }
        let mut submission = match list.kind {
            _ if public_work_stream(list) && list.graphics_stream.count!=0 => Submission::Graphics{pool:allocator.pool,head:list.graphics_stream.head,count:list.graphics_stream.count},
            _ if empty_recording(list) => Submission::Empty {
                pool: allocator.pool,
            },
            Kind::Copy
                if !matches!(
                    list.direct_mode,
                    DirectMode::ImageCopy
                        | DirectMode::ImageTransition
                        | DirectMode::ImageReadback
                        | DirectMode::ImageUpload
                ) =>
            {
                buffer_copy_submission(list, queue.adapter, allocator.pool)?
            }
            Kind::Direct if list.direct_mode == DirectMode::BufferCopy => {
                buffer_copy_submission(list, queue.adapter, allocator.pool)?
            }
            Kind::Copy | Kind::Direct if list.direct_mode == DirectMode::ImageCopy => {
                if !image_copy_closed(list) {
                    return Err(INVALID);
                }
                let (source, destination) = image_copy_operands(list).ok_or(INVALID)?;
                if source.image.adapter() != queue.adapter
                    || destination.image.adapter() != queue.adapter
                {
                    return Err(INVALID);
                }
                Submission::ImageCopy {
                    pool: allocator.pool,
                    source: unsafe{source.image.current_token_locked()?},
                    destination: unsafe{destination.image.current_token_locked()?},
                }
            }
            Kind::Compute if list.graphics_stream.count != 0 => Submission::Graphics {
                pool: allocator.pool,
                head: list.graphics_stream.head,
                count: list.graphics_stream.count,
            },
            Kind::Compute => {
                // Only the frozen private single-dispatch bundle uses this path.
                if list.runtime_error != 0 || !list.dispatched {
                    return Err(INVALID);
                }
                let pipeline = list.pipeline.as_ref().ok_or(INVALID)?;
                let root = list.root.as_ref().ok_or(INVALID)?;
                if pipeline.kind() != Kind::Compute
                    || pipeline.adapter() != queue.adapter
                    || pipeline.root_identity() != root.identity()
                {
                    return Err(INVALID);
                }
                let mut pipelines = [0; COMPUTE_STREAM_LIMIT];
                let mut arguments = [DispatchArguments::default(); COMPUTE_STREAM_LIMIT];
                pipelines[0] = pipeline.owner();
                arguments[0] = list.dispatch_arguments;
                Submission::Compute {
                    pool: allocator.pool,
                    count: 1,
                    pipelines,
                    arguments,
                    constants: [RootConstants::default(); COMPUTE_STREAM_LIMIT],
                    indirect: [IndirectWork::default(); COMPUTE_STREAM_LIMIT],
                }
            }
            Kind::Copy | Kind::Direct
                if matches!(
                    list.direct_mode,
                    DirectMode::ImageTransition
                        | DirectMode::ImageReadback
                        | DirectMode::ImageUpload
                ) =>
            {
                let transition = list.image_transition.as_ref().ok_or(INVALID)?;
                if !transition.ready(list.runtime_error != 0)
                    || transition.image.adapter() != queue.adapter
                {
                    return Err(INVALID);
                }
                Submission::ImageTransition {
                    pool: allocator.pool,
                    image_token: unsafe{transition.image.current_token_locked()?},
                    layer: transition.layer,
                    readback: transition
                        .readback
                        .as_ref()
                        .map(|readback| (readback.buffer.token(), readback.footprint)),
                    upload: transition
                        .upload
                        .as_ref()
                        .map(|upload| (upload.buffer.token(), upload.footprint)),
                }
            }
            Kind::Direct
                if list.direct_mode == DirectMode::RenderTarget && list.resolve.is_some() =>
            {
                let resolve = list.resolve.as_ref().ok_or(INVALID)?;
                if resolve.source.adapter() != queue.adapter
                    || resolve.destination.adapter() != queue.adapter
                {
                    return Err(INVALID);
                }
                Submission::Resolve {
                    pool: allocator.pool,
                    source: unsafe{resolve.source.current_token_locked()?},
                    destination: unsafe{resolve.destination.current_token_locked()?},
                    source_layer: resolve.source_layer,
                    destination_layer: resolve.destination_layer,
                }
            }
            Kind::Direct if list.direct_mode == DirectMode::RenderTarget => {
                let work = render_target_work(list).ok_or(INVALID)?;

                if list
                    .render_target
                    .as_ref()
                    .is_some_and(|target| target.adapter() != queue.adapter)
                    || list
                        .clear
                        .as_ref()
                        .is_some_and(|clear| clear.target.adapter() != queue.adapter)
                {
                    return Err(INVALID);
                }
                Submission::RenderTarget {
                    pool: allocator.pool,
                    binding: list
                        .render_target
                        .as_ref()
                        .map_or(0, |target| target.owner()),
                    clear: list.clear.as_ref().map_or(0, |clear| clear.target.owner()),
                    work,
                }
            }
            Kind::Direct if list.direct_mode == DirectMode::Draw && list.runtime_error != 0 => {
                if list.graphics_stream.count == 0 || !list.dispatched {
                    return Err(INVALID);
                }
                Submission::Graphics {
                    pool: allocator.pool,
                    head: list.graphics_stream.head,
                    count: list.graphics_stream.count,
                }
            }
            Kind::Direct => {
                let pipeline = list.pipeline.as_ref().ok_or(INVALID)?;
                let root = list.root.as_ref().ok_or(INVALID)?;
                if list.direct_flags != DIRECT_COMPLETE_STATE
                    || !(list.raster_arrays.enabled!=0 || list.direct_state.supported())
                    || pipeline.kind() != Kind::Direct
                    || pipeline.adapter() != queue.adapter
                    || pipeline.root_identity() != root.identity()
                {
                    return Err(INVALID);
                }
                let target = if list.direct_mode == DirectMode::Draw {
                    let target = list.render_target.as_ref().ok_or(INVALID)?;

                    if !list.dispatched
                        || target.adapter() != queue.adapter
                        || !pipeline.matches_rtv(target)
                        || !pipeline.matches_dsv(list.depth_target.as_ref(),list.runtime_error!=0)
                    {
                        return Err(INVALID);
                    }
                    Some(target.owner())
                } else {
                    None
                };
                Submission::Direct {
                    pool: allocator.pool,
                    pipeline: pipeline.owner(),
                    target,
                    depth_target: list.depth_target.as_ref().map_or(0, |depth| depth.owner()),
                    state: list.direct_state,
                    draw_arguments: list.draw_arguments,
                    blend_constants: list.blend_constants,
                    indexed: indexed_work(list)?,
                }
            }

            Kind::Copy => return Err(INVALID),
        };
        let mut indices = [0usize; CAPACITY];
        let mut batch_count = 0usize;
        let mut total = 0u32;
        let mut head = 0usize;
        let mut tail = 0usize;
        if let Some(refs) = batch {
            if refs.is_empty()
                || refs.len() > CAPACITY
                || refs[0].storage != list.storage
                || refs[0].cookie != list.cookie
            {
                return Err(INVALID);
            }
            for reference in refs {
                let index = registry
                    .list(reference.storage, reference.cookie)
                    .ok_or(INVALID)?;
                let member = &registry.lists[index];
                if indices[..batch_count].contains(&index)
                    || member.runtime_error == 0
                    || member.device != queue.device
                    || member.device_cookie != queue.device_cookie
                    || member.kind != queue.kind
                    || !executable(member)
                    || !buffer_transactions_ready(member)
                    || !(empty_recording(member) || public_work_stream(member))
                {
                    return Err(INVALID);
                }
                if member.operating
                    && !(scheduled.is_some() && member.scheduled_owner == queue_cookie)
                {
                    return Err(BUSY);
                }
                if member
                    .allocator
                    .as_ref()
                    .is_none_or(|a| a.adapter != queue.adapter)
                {
                    return Err(INVALID);
                }
                total = total
                    .checked_add(member.graphics_stream.count)
                    .ok_or(NO_MEMORY)?;
                if member.graphics_stream.head != 0 {
                    if head == 0 {
                        head = member.graphics_stream.head;
                    }
                    tail = member.graphics_stream.tail;
                }
                indices[batch_count] = index;
                batch_count += 1;
            }
            // Validate cross-list subresource state transitions and split-barrier handoffs atomically.
            let mut ledgers: [Option<&crate::native_command_streams::SubresourceStateLedger>;
                CAPACITY] = [None; CAPACITY];
            for (slot, &idx) in indices[..batch_count].iter().enumerate() {
                ledgers[slot] = split_ledger_ref(&registry.lists[idx]);
            }
            crate::native_command_streams::validate_batch_handoff(&ledgers[..batch_count])?;
            submission = if total == 0 {
                Submission::Empty {
                    pool: allocator.pool,
                }
            } else {
                Submission::Graphics {
                    pool: allocator.pool,
                    head,
                    count: total,
                }
            };
        }
        if batch_count==0{indices[0]=li;}
        let history=HistoryMarkers::capture(registry,&indices[..batch_count.max(1)],queue.wddm_owner!=0)?;
        // Allocate small ownership nodes before changing any source recording.
        let mut members = 0usize;
        let mut last_member = 0usize;
        for _ in 1..batch_count {
            let memory =
                unsafe { ql_dx12_native_recording_allocate(core::mem::size_of::<BatchMember>()) }
                    as *mut BatchMember;
            if memory.is_null() {
                let mut next = members;
                while next != 0 {
                    let old = next;
                    next = unsafe { (*(old as *const BatchMember)).next };
                    unsafe {
                        ql_dx12_native_recording_free(old as *mut core::ffi::c_void);
                    }
                }
                return Err(NO_MEMORY);
            }
            unsafe {
                memory.write(BatchMember {
                    next: 0,
                    origin: ListOrigin {
                        index: 0,
                        storage: 0,
                        cookie: 0,
                        generation: 0,
                    },
                    owners: None,
                });
                if last_member != 0 {
                    (*(last_member as *mut BatchMember)).next = memory as usize;
                }
            }
            if members == 0 {
                members = memory as usize;
            }
            last_member = memory as usize;
        }
        let adapter = queue.adapter;
        let origin = ListOrigin {
            index: li,
            storage: list.storage,
            cookie: list.cookie,
            generation: list.generation,
        };
        registry.lists[li].scheduled_owner = 0;
        registry.lists[li].operating = true;
        registry.lists[li].phase = Phase::Pending;
        let mut owners = take_owners(&mut registry.lists[li]);
        let original_stream = batch.map(|_| {
            (
                owners.graphics_stream.head,
                owners.graphics_stream.tail,
                owners.graphics_stream.count,
            )
        });
        let mut previous_tail = owners.graphics_stream.tail;
        let mut node = members;
        for &index in &indices[1..batch_count.max(1)] {
            let list = &mut registry.lists[index];
            let origin = ListOrigin {
                index,
                storage: list.storage,
                cookie: list.cookie,
                generation: list.generation,
            };
            list.scheduled_owner = 0;
            list.operating = true;
            list.phase = Phase::Pending;
            let other = take_owners(list);
            if other.graphics_stream.head != 0 {
                if previous_tail != 0 {
                    unsafe {
                        (*(previous_tail as *mut GraphicsRecording)).next =
                            other.graphics_stream.head;
                    }
                }
                previous_tail = other.graphics_stream.tail;
            }
            let member = unsafe { &mut *(node as *mut BatchMember) };
            member.origin = origin;
            member.owners = Some(other);
            node = member.next;
        }
        if batch.is_some() {
            owners.graphics_stream = GraphicsStream {
                predicate:0,                head,
                tail,
                count: total,
            };
        }
        registry.queues[qi].operating = true;
        registry.queues[qi].pending = Some(PendingSubmission {
            batch: members,
            original_stream,
            origin,
            owners,
            accepted: false,
            value: 0,
        });
        Ok((qi, adapter, submission,registry.queues[qi].wddm_owner,history))
    });
    let (index, adapter, mut submission,wddm_owner,history) = match owned {
        Ok(owned) => owned,
        Err(status) => return status,
    };
    let mut result = TransferResult::default();
    let hydrated = hydrate_pending_tables(index,&mut submission);
    let scope_status=if hydrated.is_ok(){unsafe{ql_dx12_wddm_submission_begin_history(wddm_owner,history.count,history.data as *const NativeHistoryMarker)}}else{0};
    let scope_entered=hydrated.is_ok() && scope_status>=0;
    let status = if let Err(error) = hydrated {
        error
    } else if scope_status<0 {scope_status} else {
        match submission {
            Submission::Empty { pool } => unsafe {
                ql_dx12_native_empty_submit(adapter, pool, &mut result)
            },
            Submission::ImageCopy {
                pool,
                source,
                destination,
            } => unsafe {
                ql_dx12_native_image_copy_submit(adapter, pool, source, destination, &mut result)
            },
            Submission::Resolve {
                pool,
                source,
                destination,
                source_layer,
                destination_layer,
            } => unsafe {
                ql_dx12_native_color_resolve_submit(
                    adapter,
                    pool,
                    source,
                    destination,
                    source_layer,
                    destination_layer,
                    &mut result,
                )
            },
            Submission::ImageTransition {
                pool,
                image_token,
                layer,
                readback,
                upload,
            } => unsafe {
                if let Some((buffer_token, footprint)) = upload {
                    ql_dx12_native_image_upload_submit(
                        adapter,
                        pool,
                        image_token,
                        layer,
                        buffer_token,
                        &footprint,
                        &mut result,
                    )
                } else if let Some((buffer_token, footprint)) = readback {
                    ql_dx12_native_image_readback_submit(
                        adapter,
                        pool,
                        image_token,
                        layer,
                        buffer_token,
                        &footprint,
                        &mut result,
                    )
                } else {
                    ql_dx12_native_image_transition_submit(
                        adapter,
                        pool,
                        image_token,
                        layer,
                        &mut result,
                    )
                }
            },
            Submission::RenderTarget {
                pool,
                binding,
                clear,
                work,
            } => unsafe {
                ql_dx12_native_render_target_submit(
                    adapter,
                    pool,
                    binding,
                    clear,
                    &work,
                    &mut result,
                )
            },
            Submission::Copy {
                pool,
                count,
                commands,
            } => unsafe {
                if count == 1 {
                    ql_dx12_native_transfer_submit(adapter, pool, commands.as_ptr(), &mut result)
                } else {
                    ql_dx12_native_transfer_submit_many(
                        adapter,
                        pool,
                        count,
                        commands.as_ptr(),
                        &mut result,
                    )
                }
            },
            Submission::Compute {
                pool,
                count,
                pipelines,
                arguments,
                constants,
                indirect,
            } => unsafe {
                ql_dx12_native_compute_submit(
                    adapter,
                    pool,
                    count,
                    pipelines.as_ptr(),
                    arguments.as_ptr(),
                    constants.as_ptr(),
                    indirect.as_ptr(),
                    &mut result,
                )
            },
            Submission::Graphics { pool, head, count } => unsafe {
                ql_dx12_native_graphics_submit(adapter, pool, head, count, &mut result)
            },
            Submission::Direct {
                pool,
                pipeline,
                target,
                depth_target,
                state,
                draw_arguments,
                blend_constants,
                indexed,
            } => unsafe {
                if let Some(indexed) = indexed {
                    ql_dx12_native_draw_indexed_submit(
                        adapter,
                        pool,
                        pipeline,
                        target.unwrap_or(0),
                        depth_target,
                        &state,
                        &indexed,
                        &blend_constants,
                        &mut result,
                    )
                } else if let Some(target) = target {
                    ql_dx12_native_draw_submit(
                        adapter,
                        pool,
                        pipeline,
                        target,
                        depth_target,
                        &state,
                        &draw_arguments,
                        &blend_constants,
                        &mut result,
                    )
                } else {
                    ql_dx12_native_direct_submit(adapter, pool, pipeline, &state, &mut result)
                }
            },
        }
    };
    if scope_entered {unsafe{ql_dx12_wddm_submission_end(wddm_owner)};}
    let status = if status >= 0 && (result.attempted != 1 || result.accepted != 1) {
        FAIL
    } else {
        status
    };
    accept_resource_uses(index,result);
    clear_finished_tables(index, result, status, true);
    let released = with_registry(|registry| {
        let released = observe(registry, index, result, status, true);
        if scheduled.is_some() && result.attempted == 0 {
            let single = [ListReference {
                storage: list,
                cookie: list_cookie,
            }];
            for reference in batch.unwrap_or(&single) {
                if let Some(li) = registry.list(reference.storage, reference.cookie) {
                    registry.lists[li].scheduled_owner = queue_cookie;
                    registry.lists[li].operating = true;
                }
            }
        }
        released
    });
    if let Some(released) = released {
        release_recordings(released);
    }
    if valid_result(result) { status } else { FAIL }
}
/// A scheduler worker observes only receipts owned by its own queue. Idle
/// queues need no Vulkan poll and must not acquire unrelated backend work.
pub fn fence_queue_has_pending(storage:usize,cookie:u64)->bool{
    with_registry(|r|r.queue(storage,cookie).is_some_and(|i|r.queues[i].pending.is_some()))
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_copy_poll(
    queue: usize,
    cookie: u64,
    output: *mut Completion,
    drain: u8,
) -> i32 {
    if output.is_null() || drain > 1 {
        return INVALID;
    }
    let owned = with_registry(|registry| {
        let index = registry.queue(queue, cookie).ok_or(INVALID)?;
        if registry.queues[index].operating {
            return Err(BUSY);
        }
        registry.queues[index].operating = true;
        Ok((index, registry.queues[index].adapter))
    });
    let (index, adapter) = match owned {
        Ok(owned) => owned,
        Err(status) => return status,
    };
    let mut result = TransferResult::default();
    let status = if drain != 0 {
        unsafe { ql_dx12_native_transfer_drain(adapter, &mut result) }
    } else {
        unsafe { ql_dx12_native_transfer_poll(adapter, &mut result) }
    };
    let removed=with_registry(|registry|{let q=&registry.queues[index];(q.device,q.device_cookie,q.pending.as_ref().map_or(0,|p|p.value))});
    let status=if status>=0&&native_objects::device_status(removed.0,removed.1)==native_objects::DEVICE_REMOVED{
        if removed.2!=0&&result.completed>=removed.2{result.drain_complete=1;}
        native_objects::DEVICE_REMOVED
    }else{status};
    clear_finished_tables(index, result, status, false);
    let report = with_registry(|registry| {
        let released = observe(registry, index, result, status, false);
        let queue = &registry.queues[index];
        let report = (|| {
            if !valid_result(result) {
                return Err(FAIL);
            }
            if queue.fault < 0 {
                return Err(queue.fault);
            }
            if status < 0 {
                return Err(status);
            }
            Ok(Completion {
                version: COMPLETION_VERSION,
                bytes: core::mem::size_of::<Completion>() as u32,
                state: if queue.pending.is_some() {
                    PENDING
                } else if queue.has_submission {
                    COMPLETE
                } else {
                    IDLE
                },
                reserved: 0,
                submitted: result.submitted,
                completed: result.completed,
            })
        })();
        (report, released)
    });
    let (report, released) = report;
    if let Some(released) = released {
        release_recordings(released);
    }

    match report {
        Ok(report) => {
            unsafe { output.write(report) };
            0
        }
        Err(status) => status,
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_runtime_poll(storage:usize,cookie:u64,output:*mut Completion)->i32 {
    let public=with_registry(|r|r.queue(storage,cookie).is_some_and(|i|r.queues[i].public_queue && r.queues[i].managed_fences));
    unsafe extern "C"{fn ql_dx12_native_fences_pump();fn ql_dx12_fence_queue_empty(storage:usize,cookie:u64)->u8;}
    if public{unsafe{ql_dx12_native_fences_pump()};}
    let status=unsafe{ql_dx12_native_copy_poll(storage,cookie,output,0)};
    if status>=0 && public && unsafe{ql_dx12_fence_queue_empty(storage,cookie)}==0 {
        unsafe{(*output).state=PENDING};
    }status
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_copy_list_retire(
    device: usize,
    device_cookie: u64,
    storage: usize,
    cookie: u64,
) -> i32 {
    let owned = with_registry(|registry| {
        let index = registry.list(storage, cookie).ok_or(INVALID)?;
        let slot = &mut registry.lists[index];
        if slot.device != device || slot.device_cookie != device_cookie {
            return Err(INVALID);
        }
        if slot.operating || slot.bundle_readers!=0 || slot.phase == Phase::Pending {
            return Err(BUSY);
        }
        let list = core::mem::replace(
            slot,
            List {
                state: State::Retiring,
                ..List::vacant()
            },
        );
        Ok((index, list))
    });
    let (index, mut list) = match owned {
        Ok(owned) => owned,
        Err(status) => return status,
    };
    if let Some(recording) = list.recording.take() {
        native_objects::end_allocator_recording(recording);
    }
    release_owners(take_owners(&mut list));
    release_claim(list.claim);
    with_registry(|registry| registry.lists[index] = List::vacant());
    0
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_copy_queue_retire(
    device: usize,
    device_cookie: u64,
    storage: usize,
    cookie: u64,
) -> i32 {
    retire_queue(device, device_cookie, storage, cookie, false)
}

/// Device destruction must settle even healthy outstanding submissions before
/// releasing the allocator and resources held by their completion receipts.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_copy_queue_retire_owned(
    device: usize, device_cookie: u64, storage: usize, cookie: u64,
) -> i32 {
    retire_queue(device, device_cookie, storage, cookie, true)
}

fn retire_queue(device: usize, device_cookie: u64, storage: usize, cookie: u64, destroying_device: bool) -> i32 {
    let acquire = |try_drain| {
        with_registry(|registry| {
            let index = registry
                .queue_for_retirement(storage, cookie)
                .ok_or(INVALID)?;
            let queue = &mut registry.queues[index];

            if queue.device != device || queue.device_cookie != device_cookie {
                return Err(INVALID);
            }
            if queue.operating || queue.presentation_references != 0 {
                return Err(BUSY);
            }
            if queue.pending.is_some() {
                let status = unsafe { ql_dx12_native_parent_status_locked(queue.adapter) };

                if try_drain && (destroying_device || status == native_objects::DEVICE_REMOVED) {
                    return Ok(None);
                }
                return Err(BUSY);
            }
            queue.operating = true;
            Ok(Some(queue.state == State::Live && queue.managed_fences))
        })
    };
    let managed = match acquire(true) {
        Ok(None) => {
            let mut completion = Completion::default();

            // A failed or incomplete drain leaves the exact pending owner
            // attached. The next admission observes that pin and returns BUSY.
            let _ = unsafe { ql_dx12_native_copy_poll(storage, cookie, &mut completion, 1) };
            acquire(false)
        }
        other => other,
    };
    match managed {
        Err(status) => return status,
        Ok(Some(true)) => {
            let status = unsafe { ql_dx12_fence_queue_detach(storage, cookie) };
            if status < 0 {
                end_queue_operation(storage, cookie, 0);
                return status;
            }
        }
        Ok(Some(false)) => (),
        Ok(None) => unreachable!("no second drain attempt"),
    }
    let owned = with_registry(|registry| {
        let index = registry
            .queue_for_retirement(storage, cookie)
            .ok_or(INVALID)?;
        let slot = &mut registry.queues[index];
        if slot.device != device || slot.device_cookie != device_cookie {
            return Err(INVALID);
        }
        assert!(slot.operating && slot.pending.is_none() && slot.presentation_references == 0);
        slot.state = State::Retiring;
        Ok((index, slot.claim, slot.wddm_owner))
    });
    let (index, claim, wddm_owner) = match owned {
        Ok(owned) => owned,
        Err(status) => return status,
    };
    let status = unsafe { ql_dx12_wddm_queue_close(wddm_owner) };
    if status < 0 {
        with_registry(|registry| registry.queues[index].operating = false);
        return status;
    }
    release_claim(claim);
    with_registry(|registry| registry.queues[index] = Queue::vacant());
    0
}

/// A void runtime destructor may return while GPU or OS cleanup still owns
/// the native generation. Release the runtime address, preserving all receipt,
/// scheduler,context and device owners. No completion or cancellation is implied.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_copy_queue_destroy_deferred(device:usize,device_cookie:u64,storage:usize,cookie:u64)->i32 {
    let claim=with_registry(|registry|{
        let index=registry.queue_for_retirement(storage,cookie).ok_or(INVALID)?;
        let queue=&mut registry.queues[index];
        if queue.device!=device || queue.device_cookie!=device_cookie{return Err(INVALID);}
        if queue.operating{return Err(BUSY);}
        queue.operating=true;Ok((index,queue.claim,queue.state==State::Live && queue.managed_fences,queue.wddm_owner))
    });
    let (index,claim,managed,wddm)=match claim{Ok(value)=>value,Err(status)=>return status};
    // Published CPU waits and unsent work still need their runtime queue.
    // Detach only an empty scheduler;do not silently cancel those operations.
    if managed {
        let status=unsafe{ql_dx12_fence_queue_detach(storage,cookie)};
        if status<0{with_registry(|r|r.queues[index].operating=false);return status;}
        with_registry(|registry|registry.queues[index].managed_fences=false);
    }
    unsafe extern "C"{fn ql_dx12_wddm_queue_detach_runtime(owner:usize)->i32;}
    let sealed=unsafe{ql_dx12_wddm_queue_detach_runtime(wddm)};
    if sealed<0{with_registry(|r|r.queues[index].operating=false);return sealed;}
    let status=native_objects::detach_queue_runtime_key(claim);
    with_registry(|registry|{
        let queue=&mut registry.queues[index];assert!(queue.operating && queue.claim==claim);
        if status>=0{queue.runtime_detached=true;}queue.operating=false;
    });status
}

/// Queue creation is a normal caller-thread opportunity to collect finished
/// detached generations. Pending receipts keep their exact native owners;
/// collection needs no extra thread and never touches freed runtime storage.
fn collect_detached_queues(device:usize,cookie:u64) {
    let candidates=with_registry(|registry|core::array::from_fn::<_,CAPACITY,_>(|i|{
        let q=&registry.queues[i];
        (q.state!=State::Vacant && q.runtime_detached && !q.operating && q.device==device && q.device_cookie==cookie)
            .then_some((q.storage,q.cookie,q.pending.is_some()))
    }));
    for (storage,generation,pending) in candidates.into_iter().flatten(){
        if pending {
            let mut completion=Completion::default();
            let _=unsafe{ql_dx12_native_copy_poll(storage,generation,&mut completion,0)};
        }
        let _=retire_queue(device,cookie,storage,generation,false);
    }
}

/// Once a queue context is published, acquire its paging queue explicitly.
/// A runtime callback can reenter, so only retain scalar ownership under the
/// policy lock and keep the native queue busy until actual callback completion.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_prepare_paging(
    storage: usize,
    cookie: u64,
    output: *mut core::ffi::c_void,
) -> i32 {
    let owner = with_registry(|registry| {
        let index = registry.queue(storage, cookie).ok_or(INVALID)?;
        let queue = &mut registry.queues[index];
        if queue.operating {
            return Err(BUSY);
        }
        if queue.wddm_owner == 0 {
            return Err(NO_INTERFACE);
        }
        let status = unsafe { ql_dx12_native_parent_status_locked(queue.adapter) };
        if status < 0 {
            return Err(status);
        }
        queue.operating = true;
        Ok(queue.wddm_owner)
    });
    let owner = match owner {
        Ok(owner) => owner,
        Err(status) => return status,
    };
    let status = unsafe { ql_dx12_wddm_paging_prepare(owner, output) };
    with_registry(|registry| {
        let index = registry
            .queue(storage, cookie)
            .expect("paging operation owns the queue");
        let queue = &mut registry.queues[index];
        assert!(queue.operating);
        queue.operating = false;
        if status < 0 {
            status
        } else {
            unsafe { ql_dx12_native_parent_status_locked(queue.adapter) }
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_copy_list_size(
    device: usize,
    device_cookie: u64,
    allocator: usize,
    allocator_cookie: u64,
) -> usize {
    match native_objects::retain_copy_allocator(device, device_cookie, allocator, allocator_cookie)
    {
        Ok(lease) => {
            native_objects::release_command_allocator(lease);
            native_objects::STORAGE_BYTES
        }
        Err(_) => 0,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_copy_list_create(
    device: usize,
    cookie: u64,
    storage: usize,
    allocator: usize,
    allocator_cookie: u64,
    output: *mut u64,
) -> i32 {
    unsafe {
        create_list(
            device,
            cookie,
            storage,
            allocator,
            allocator_cookie,
            Kind::Copy,
            DirectMode::State,
            false,
            output,
        )
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_compute_list_create(
    device: usize,
    cookie: u64,
    storage: usize,
    allocator: usize,
    allocator_cookie: u64,
    output: *mut u64,
) -> i32 {
    unsafe {
        create_list(
            device,
            cookie,
            storage,
            allocator,
            allocator_cookie,
            Kind::Compute,
            DirectMode::State,
            false,
            output,
        )
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_compute_list_size(
    device: usize,
    cookie: u64,
    allocator: usize,
    allocator_cookie: u64,
) -> usize {
    match native_objects::retain_compute_allocator(device, cookie, allocator, allocator_cookie) {
        Ok(lease) => {
            native_objects::release_command_allocator(lease);
            native_objects::STORAGE_BYTES
        }
        Err(_) => 0,
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_direct_list_create(
    device: usize,
    cookie: u64,
    storage: usize,
    allocator: usize,
    allocator_cookie: u64,
    output: *mut u64,
) -> i32 {
    unsafe {
        create_list(
            device,
            cookie,
            storage,
            allocator,
            allocator_cookie,
            Kind::Direct,
            DirectMode::State,
            false,
            output,
        )
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_direct_list_size(
    device: usize,
    cookie: u64,
    allocator: usize,
    allocator_cookie: u64,
) -> usize {
    match native_objects::retain_direct_allocator(device, cookie, allocator, allocator_cookie) {
        Ok(lease) => {
            native_objects::release_command_allocator(lease);
            native_objects::STORAGE_BYTES
        }
        Err(_) => 0,
    }
}
fn binding_begin(storage: usize, cookie: u64, kind: Kind) -> Result<(usize, usize, u64), i32> {
    with_registry(|registry| {
        let index = registry.list(storage, cookie).ok_or(INVALID)?;
        let list = &mut registry.lists[index];
        if list.operating {
            return Err(BUSY);
        }
        let direct_compute = list.kind == Kind::Direct && kind == Kind::Compute
            && list.runtime_error != 0 && list.direct_mode == DirectMode::Draw;
        if (list.kind != kind && !direct_compute)
            || list.phase != Phase::Recording
            || (list.dispatched
                && !(list.runtime_error != 0
                    && (kind == Kind::Compute
                        || (kind == Kind::Direct && list.direct_mode == DirectMode::Draw))))
            || (kind == Kind::Direct
                && !matches!(list.direct_mode, DirectMode::State | DirectMode::Draw))
        {
            if !matches!(list.phase, Phase::Pending | Phase::Complete) {
                list.phase = Phase::Invalid;
            }
            return Err(INVALID);
        }
        if matches!(kind,Kind::Direct|Kind::Compute) && list.root_stage!=kind {
            core::mem::swap(&mut list.root,&mut list.other_root.root);
            core::mem::swap(&mut list.root_values,&mut list.other_root.values);
            core::mem::swap(&mut list.cbv_bindings,&mut list.other_root.cbvs);
            core::mem::swap(&mut list.table_handles,&mut list.other_root.tables);
            list.root_stage=kind;
        }
        list.operating = true;
        Ok((index, list.device, list.device_cookie))
    })
}
fn set_pipeline(
    storage: usize,
    cookie: u64,
    pipeline: usize,
    pipeline_cookie: u64,
    kind: Kind,
) -> i32 {
    let (index, device, device_cookie) = match binding_begin(storage, cookie, kind) {
        Ok(owner) => owner,
        Err(status) => return status,
    };
    let pipeline_kind = if kind==Kind::Direct && with_registry(|r|r.lists[index].runtime_error!=0) {
        match native_pipelines::pipeline_is_compute(device,device_cookie,pipeline,pipeline_cookie) {
            Ok(true)=>Kind::Compute, Ok(false)=>Kind::Direct,
            Err(e)=>{binding_failed(index);return e;}
        }
    } else { kind };
    let retained = match pipeline_kind {
        Kind::Compute => native_pipelines::retain_compute_pipeline(
            device,
            device_cookie,
            pipeline,
            pipeline_cookie,
        )
        .map(PipelineBinding::Compute),
        Kind::Direct => native_pipelines::retain_graphics_pipeline(
            device,
            device_cookie,
            pipeline,
            pipeline_cookie,
        )
        .map(PipelineBinding::Graphics),
        Kind::Copy => Err(INVALID),
    };
    let mut candidate = match retained {
        Ok(lease) => Some(lease),
        Err(status) => {
            binding_failed(index);
            return status;
        }
    };
    let committed = native_objects::with_device_admission(device, device_cookie, || {
        // Admission holds the common policy lock; the operating list cannot
        // retire/reset while acquiring this exact typed owner outside the lock.
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let list = &mut registry.lists[index];
        let previous = list
            .pipeline
            .replace(candidate.take().expect("candidate owns pipeline"));
        list.operating = false;
        Ok(previous)
    });
    match committed {
        Ok(previous) => {
            if let Some(previous) = previous {
                previous.release();
            }
            0
        }
        Err(status) => {
            binding_failed(index);
            candidate
                .expect("failed admission retains candidate")
                .release();
            status
        }
    }
}

fn binding_failed(index: usize) {
    with_registry(|registry| {
        registry.lists[index].operating = false;
        registry.lists[index].phase = Phase::Invalid;
    });
}

/// Genuine ClearRootArguments zeroes all root argument storage regardless of
/// the currently selected root or command family. Consumed command snapshots
/// own independent references and are intentionally untouched. Bound heaps,
/// root signature, pipeline and non-root dynamic state remain selected.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_clear_root_arguments(storage: usize, cookie: u64) -> i32 {
    let prepared = with_registry(|registry| {
        let index = registry.list(storage, cookie).ok_or(INVALID)?;
        let list = &mut registry.lists[index];
        if list.operating {
            return Err(BUSY);
        }
        if list.phase != Phase::Recording || list.runtime_error == 0 {
            if !matches!(list.phase, Phase::Pending | Phase::Complete) {
                list.phase = Phase::Invalid;
            }
            return Err(INVALID);
        }
        list.operating = true;
        Ok((index, list.device, list.device_cookie))
    });
    let (index, device, device_cookie) = match prepared {
        Ok(value) => value,
        Err(status) => return status,
    };
    let committed = native_objects::with_device_admission(device, device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let list = &mut registry.lists[index];
        list.root_values = [0; 64];
        list.table_handles = [0; 64];
        let removed = core::mem::take(&mut list.cbv_bindings);
        list.other_root.values=[0;64];list.other_root.tables=[0;64];
        let other=core::mem::take(&mut list.other_root.cbvs);
        list.operating = false;
        Ok((removed,other))
    });
    match committed {
        Ok((removed,other)) => {
            release_cbv_bindings(removed);release_cbv_bindings(other);
            0
        }
        Err(status) => {
            binding_failed(index);
            status
        }
    }
}

fn set_root(storage: usize, cookie: u64, root: usize, root_cookie: u64, kind: Kind) -> i32 {
    let (index, device, device_cookie) = match binding_begin(storage, cookie, kind) {
        Ok(owner) => owner,
        Err(status) => return status,
    };
    let mut candidate =
        match native_shaders::retain_empty_root_binding(device, device_cookie, root, root_cookie) {
            Ok(lease) => Some(lease),
            Err(status) => {
                binding_failed(index);
                return status;
            }
        };
    let committed = native_objects::with_device_admission(device, device_cookie, || {
        // Only a pure state swap runs while native admission owns the lock.
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let list = &mut registry.lists[index];
        let next = candidate.take().expect("candidate owns root");
        let changed = list
            .root
            .as_ref()
            .is_none_or(|previous| previous.identity() != next.identity());
        let removed = if changed {
            core::mem::take(&mut list.cbv_bindings)
        } else {
            CbvBindings::new()
        };
        if changed {
            // D3D leaves a changed root's arguments undefined. Select zero as
            // initial internal storage; rebinding the same root preserves bits.
            list.root_values = [0; 64];
            list.table_handles = [0; 64];
        }
        let previous = list.root.replace(next);
        list.operating = false;
        Ok((previous, removed))
    });
    match committed {
        Ok((previous, removed)) => {
            release_cbv_bindings(removed);
            if let Some(previous) = previous {
                native_shaders::release_empty_root_binding(previous);
            }
            0
        }
        Err(status) => {
            binding_failed(index);
            native_shaders::release_empty_root_binding(
                candidate.expect("failed admission retains root"),
            );
            status
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_graphics_root_cbv(
    storage: usize,
    cookie: u64,
    parameter: u32,
    address: u64,
) -> i32 {
    set_root_buffer(storage, cookie, Kind::Direct, parameter, address, 2)
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_compute_root_cbv(
    storage: usize,
    cookie: u64,
    parameter: u32,
    address: u64,
) -> i32 {
    set_root_buffer(storage, cookie, Kind::Compute, parameter, address, 2)
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_graphics_root_srv(
    storage: usize,
    cookie: u64,
    parameter: u32,
    address: u64,
) -> i32 {
    set_root_buffer(storage, cookie, Kind::Direct, parameter, address, 3)
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_compute_root_srv(
    storage: usize,
    cookie: u64,
    parameter: u32,
    address: u64,
) -> i32 {
    set_root_buffer(storage, cookie, Kind::Compute, parameter, address, 3)
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_graphics_root_uav(
    storage: usize,
    cookie: u64,
    parameter: u32,
    address: u64,
) -> i32 {
    set_root_buffer(storage, cookie, Kind::Direct, parameter, address, 4)
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_compute_root_uav(
    storage: usize,
    cookie: u64,
    parameter: u32,
    address: u64,
) -> i32 {
    set_root_buffer(storage, cookie, Kind::Compute, parameter, address, 4)
}
fn set_root_buffer(
    storage: usize,
    cookie: u64,
    kind: Kind,
    parameter: u32,
    address: u64,
    buffer_kind: u32,
) -> i32 {
    if address % (if buffer_kind == 2 { 256 } else { 4 }) != 0 {
        return INVALID;
    }
    let (index, device, device_cookie) = match binding_begin(storage, cookie, kind) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let selected = with_registry(|r| {
        let list = &r.lists[index];
        if list.runtime_error == 0 || (kind == Kind::Direct && list.direct_mode != DirectMode::Draw)
        {
            return Err(NO_INTERFACE);
        }
        let plan = list.root.as_ref().ok_or(INVALID)?.plan();
        if parameter >= plan.count || plan.parameters[parameter as usize].kind != buffer_kind {
            return Err(INVALID);
        }
        Ok(plan.parameters[parameter as usize].offset)
    });
    let offset = match selected {
        Ok(v) => v,
        Err(e) => {
            binding_failed(index);
            return e;
        }
    };
    let candidate = if address == 0 {
        None
    } else {
        match retain_cbv_binding(
            device,
            device_cookie,
            parameter,
            offset,
            buffer_kind,
            address,
            0,
        ) {
            Ok(node) => Some(node),
            Err(e) => {
                binding_failed(index);
                return e;
            }
        }
    };
    let mut candidate = candidate;
    let committed = native_objects::with_device_admission(device, device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let list = &mut registry.lists[index];
        let old = core::mem::take(&mut list.cbv_bindings);
        let mut next = old.head;
        let mut removed = CbvBindings::new();
        for _ in 0..old.count {
            let node = next;
            let entry = unsafe { &*(node as *const CbvBindingNode) };
            next = entry.next;
            if entry.work.parameter == parameter {
                removed.append(node);
            } else {
                list.cbv_bindings.append(node);
            }
        }
        assert!(next == 0);
        if let Some(node) = candidate.take() {
            list.cbv_bindings.append(node);
        }
        list.operating = false;
        Ok(removed)
    });
    match committed {
        Ok(old) => {
            release_cbv_bindings(old);
            0
        }
        Err(e) => {
            if let Some(node) = candidate {
                let mut c = CbvBindings::new();
                c.append(node);
                release_cbv_bindings(c);
            }
            binding_failed(index);
            e
        }
    }
}

/// Genuine graphics root constants snapshot caller bytes while Operating pins
/// the selected current root. Only pure state publication holds native admission.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_graphics_root_constants(
    storage: usize,
    cookie: u64,
    parameter: u32,
    count: u32,
    values: *const u32,
    offset: u32,
) -> i32 {
    unsafe {
        set_root_constants(
            storage,
            cookie,
            Kind::Direct,
            parameter,
            count,
            values,
            offset,
        )
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_compute_root_constants(
    storage: usize,
    cookie: u64,
    parameter: u32,
    count: u32,
    values: *const u32,
    offset: u32,
) -> i32 {
    unsafe {
        set_root_constants(
            storage,
            cookie,
            Kind::Compute,
            parameter,
            count,
            values,
            offset,
        )
    }
}
unsafe fn set_root_constants(
    storage: usize,
    cookie: u64,
    kind: Kind,
    parameter: u32,
    count: u32,
    values: *const u32,
    offset: u32,
) -> i32 {
    if count > 64 || (count != 0 && values.is_null()) {
        return INVALID;
    }
    let (index, device, device_cookie) = match binding_begin(storage, cookie, kind) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let selected = with_registry(|registry| {
        let list = &registry.lists[index];
        if list.runtime_error == 0 || (kind == Kind::Direct && list.direct_mode != DirectMode::Draw)
        {
            return Err(NO_INTERFACE);
        }
        let root = list.root.as_ref().ok_or(INVALID)?;
        let plan = root.plan();
        if parameter >= plan.count {
            return Err(INVALID);
        }
        let entry = plan.parameters[parameter as usize];
        if entry.kind != 1 {
            return Err(INVALID);
        }
        if offset > entry.words || count > entry.words - offset {
            return Err(INVALID);
        }
        Ok((entry.offset + offset) as usize)
    });
    let destination = match selected {
        Ok(v) => v,
        Err(e) => {
            binding_failed(index);
            return e;
        }
    };
    let mut copied = [0; 64];
    for i in 0..count as usize {
        copied[i] = unsafe { values.add(i).read_unaligned() };
    }
    let committed = native_objects::with_device_admission(device, device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let list = &mut registry.lists[index];
        list.root_values[destination..destination + count as usize]
            .copy_from_slice(&copied[..count as usize]);
        list.operating = false;
        Ok(())
    });
    match committed {
        Ok(()) => 0,
        Err(e) => {
            binding_failed(index);
            e
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_compute_set_pipeline(
    storage: usize,
    cookie: u64,
    pipeline: usize,
    pipeline_cookie: u64,
) -> i32 {
    set_pipeline(storage, cookie, pipeline, pipeline_cookie, Kind::Compute)
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_compute_set_root(
    storage: usize,
    cookie: u64,
    root: usize,
    root_cookie: u64,
) -> i32 {
    set_root(storage, cookie, root, root_cookie, Kind::Compute)
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_direct_set_pipeline(
    storage: usize,
    cookie: u64,
    pipeline: usize,
    pipeline_cookie: u64,
) -> i32 {
    set_pipeline(storage, cookie, pipeline, pipeline_cookie, Kind::Direct)
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_direct_set_root(
    storage: usize,
    cookie: u64,
    root: usize,
    root_cookie: u64,
) -> i32 {
    set_root(storage, cookie, root, root_cookie, Kind::Direct)
}

fn direct_state_commit(
    storage: usize,
    cookie: u64,
    commit: impl FnOnce(&mut List) -> Result<(), i32>,
) -> i32 {
    let (index, device, device_cookie) = match binding_begin(storage, cookie, Kind::Direct) {
        Ok(owner) => owner,
        Err(status) => return status,
    };
    let adapter = with_registry(|registry| {
        registry.lists[index]
            .allocator
            .as_ref()
            .expect("recording list retains allocator")
            .adapter
    });
    let status = unsafe { ql_dx12_native_parent_status(adapter) };
    if status < 0 {
        binding_failed(index);
        return status;
    }
    let result = native_objects::with_device_admission(device, device_cookie, || {
        // The operating owner pins list identity while this pure native-fault
        // admitted state update owns the one common policy lock.
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let list = &mut registry.lists[index];
        commit(list)?;
        list.operating = false;
        Ok(())
    });
    match result {
        Ok(()) => 0,
        Err(status) => {
            binding_failed(index);
            status
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_direct_set_topology(
    storage: usize,
    cookie: u64,
    topology: u32,
) -> i32 {
    direct_state_commit(storage, cookie, |list| {
        if list.runtime_error != 0 && topology == 0 {
            list.direct_topology = 0;
            list.direct_flags &= !DIRECT_TOPOLOGY_SET;
            return Ok(());
        }
        if native_pipelines::topology_class(topology).is_none()
            || (list.runtime_error == 0 && topology != DIRECT_TOPOLOGY_TRIANGLELIST)
        {
            return Err(INVALID);
        }
        list.direct_topology = topology;
        list.direct_flags |= DIRECT_TOPOLOGY_SET;
        Ok(())
    })
}

/// Capture the complete official viewport/scissor arrays in the list generation.
/// The C shim snapshots caller storage before this pure Rust commit.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_raster_array(storage:usize,cookie:u64,scissors:u32,count:u32,states:*const DirectState)->i32{
    if scissors>1 || count>RASTER_ARRAY_LIMIT as u32 || (count!=0 && states.is_null()){return INVALID;}
    let mut values=[DirectState::default();RASTER_ARRAY_LIMIT];
    for i in 0..count as usize{values[i]=unsafe{states.add(i).read()};}
    direct_state_commit(storage,cookie,|list|{
        if list.runtime_error==0 || list.bundle{return Err(INVALID);}
        for v in &values[..count as usize]{
            if scissors==0{
                if !v.runtime_viewport_valid(){return Err(INVALID);}
            }else if !v.runtime_scissor_valid(){return Err(INVALID);}
        }
        list.raster_arrays.enabled=1;
        if scissors==0{list.raster_arrays.viewport_count=count;list.direct_flags|=DIRECT_VIEWPORT_SET;}else{list.raster_arrays.scissor_count=count;list.direct_flags|=DIRECT_SCISSOR_SET;}
        for i in 0..RASTER_ARRAY_LIMIT{
            let target=&mut list.raster_arrays.states[i];let value=values[i];
            if scissors==0{target.viewport_x=value.viewport_x;target.viewport_y=value.viewport_y;target.viewport_width=value.viewport_width;target.viewport_height=value.viewport_height;target.min_depth=value.min_depth;target.max_depth=value.max_depth;}
            else{target.scissor_left=value.scissor_left;target.scissor_top=value.scissor_top;target.scissor_right=value.scissor_right;target.scissor_bottom=value.scissor_bottom;}
        }
        // The first scalar remains a fallback for unchanged private backends.
        let first=list.raster_arrays.states[0];let stencil=list.direct_state.stencil_reference;list.direct_state=first;list.direct_state.stencil_reference=stencil;
        Ok(())
    })
}

/// C passes one immutable copied official viewport normalized into this local
/// scalar snapshot. Only viewport members are consumed by this setter.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_direct_set_viewport(
    storage: usize,
    cookie: u64,
    state: *const DirectState,
) -> i32 {
    if state.is_null() {
        return INVALID;
    }
    let state = unsafe { state.read() };
    direct_state_commit(storage, cookie, |list| {
        if !state.viewport_valid() {
            return Err(INVALID);
        }
        list.direct_state.viewport_x = state.viewport_x;
        list.direct_state.viewport_y = state.viewport_y;
        list.direct_state.viewport_width = state.viewport_width;
        list.direct_state.viewport_height = state.viewport_height;
        list.direct_state.min_depth = state.min_depth;
        list.direct_state.max_depth = state.max_depth;
        if list.raster_arrays.enabled!=0 {
            list.raster_arrays.viewport_count=1;let first=&mut list.raster_arrays.states[0];
            first.viewport_x=state.viewport_x;first.viewport_y=state.viewport_y;first.viewport_width=state.viewport_width;
            first.viewport_height=state.viewport_height;first.min_depth=state.min_depth;first.max_depth=state.max_depth;
        }
        list.direct_flags |= DIRECT_VIEWPORT_SET;
        Ok(())
    })
}

/// Only scissor members of the immutable C snapshot are consumed here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_direct_set_scissor(
    storage: usize,
    cookie: u64,
    state: *const DirectState,
) -> i32 {
    if state.is_null() {
        return INVALID;
    }
    let state = unsafe { state.read() };
    direct_state_commit(storage, cookie, |list| {
        if !state.scissor_valid() {
            return Err(INVALID);
        }
        list.direct_state.scissor_left = state.scissor_left;
        list.direct_state.scissor_top = state.scissor_top;
        list.direct_state.scissor_right = state.scissor_right;
        list.direct_state.scissor_bottom = state.scissor_bottom;
        if list.raster_arrays.enabled!=0 {
            list.raster_arrays.scissor_count=1;let first=&mut list.raster_arrays.states[0];
            first.scissor_left=state.scissor_left;first.scissor_top=state.scissor_top;
            first.scissor_right=state.scissor_right;first.scissor_bottom=state.scissor_bottom;
        }
        list.direct_flags |= DIRECT_SCISSOR_SET;
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_compute_dispatch(
    storage: usize,
    cookie: u64,
    x: u32,
    y: u32,
    z: u32,
) -> i32 {
    record_compute_dispatch(storage, cookie, x, y, z, None)
}
fn record_compute_dispatch(
    storage: usize,
    cookie: u64,
    x: u32,
    y: u32,
    z: u32,
    indirect: Option<IndirectRequest>,
) -> i32 {
    let (index, device, device_cookie) = match binding_begin(storage, cookie, Kind::Compute) {
        Ok(owner) => owner,
        Err(status) => return status,
    };
    let arguments = DispatchArguments { x, y, z };
    let snapshot = with_registry(|registry| {
        let list = &registry.lists[index];
        if list.runtime_error!=0 && list.graphics_stream.count==u32::MAX{return Err(NO_MEMORY);}
        if indirect.is_some() && list.runtime_error == 0 {
            return Err(INVALID);
        }
        let pipeline = match list.pipeline.as_ref() {
            Some(PipelineBinding::Compute(p)) => p,
            _ => return Err(INVALID),
        };
        let root = list.root.as_ref().ok_or(INVALID)?;
        if pipeline.buffers.bytes
            .iter()
            .enumerate()
            .any(|(i, bytes)| *bytes != 0 && matches!(binding_plan(root,&pipeline.buffers).parameters[i].kind, 4 | 7) && pipeline.buffers.storage_uavs & (1u64 << i) == 0)
            && (indirect.is_some_and(|r| r.count != 0)
                || (indirect.is_none() && [x, y, z] != [1, 1, 1]))
        {
            return Err(NO_INTERFACE);
        }
        if !arguments.supported()
            || !(if list.runtime_error != 0 {
                unsafe { root.matches_pipeline_locked(pipeline.root_identity()) }
            } else {
                pipeline.root_identity() == root.identity()
            })
            || (list.runtime_error == 0 && (root.plan().words != 0 || x != 1 || y != 1 || z != 1))
        {
            return Err(INVALID);
        }
        Ok((
            list.runtime_error != 0,
            pipeline.adapter(),
            pipeline.caller_identity(),
            root.caller_identity(),
            snapshot_root_constants(list,&pipeline.buffers)?,
            snapshot_cbvs(list, &pipeline.buffers)?,
            indirect.and_then(|r| buffer_use_state_for(list,r.buffer,r.buffer_cookie,native_resources::INDIRECT_ARGUMENT)),
        ))
    });
    let (genuine, adapter, pipeline_id, root_id, mut constants, cbv_snapshots, indirect_state) =
        match snapshot {
            Ok(snapshot) => snapshot,
            Err(status) => {
                binding_failed(index);
                return status;
            }
        };
    let parent = unsafe { ql_dx12_native_parent_status(adapter) };
    if parent < 0 {
        binding_failed(index);
        return parent;
    }
    // Operating pins the selected current bindings while independent unique
    // references are acquired outside the common admission lock. A failed
    // acquisition/commit releases only these candidates, never old commands.
    let mut candidate = if genuine {
        let pipeline = match native_pipelines::retain_compute_pipeline(
            device,
            device_cookie,
            pipeline_id.0,
            pipeline_id.1,
        ) {
            Ok(p) => p,
            Err(status) => {
                binding_failed(index);
                return status;
            }
        };
        let root = match native_shaders::retain_empty_root_binding(
            device,
            device_cookie,
            root_id.0,
            root_id.1,
        ) {
            Ok(r) => r,
            Err(status) => {
                native_pipelines::release_compute_pipeline(pipeline);
                binding_failed(index);
                return status;
            }
        };
        let cbvs = match retain_cbv_snapshots(device, device_cookie, cbv_snapshots) {
            Ok(c) => c,
            Err(e) => {
                native_shaders::release_empty_root_binding(root);
                native_pipelines::release_compute_pipeline(pipeline);
                binding_failed(index);
                return e;
            }
        };
        constants.cbv_head = cbvs.head as u64;
        constants.cbv_count = cbvs.count;
        Some(ComputeRecording {
            pipeline,
            root,
            arguments,
            constants,
            cbvs,
            indirect: None,
            indirect_work: IndirectWork::default(),
        })
    } else {
        None
    };
    if let Some(request) = indirect {
        let retained = (|| -> Result<(IndirectRecording, IndirectWork), i32> {
            if request.count_buffer != 0 || request.count_cookie != 0 {
                return Err(NO_INTERFACE);
            }
            let signature = crate::native_signatures::retain_signature(
                device,
                device_cookie,
                request.signature,
                request.signature_cookie,
            )?;
            if signature.kind != 2 {
                crate::native_signatures::release_signature(signature);
                return Err(NO_INTERFACE);
            }
            let arguments = match u64::from(request.count)
                .checked_mul(u64::from(signature.stride))
                .ok_or(INVALID)
                .and_then(|bytes| {
                    native_resources::retain_indirect_read(
                        device,
                        device_cookie,
                        request.buffer,
                        request.buffer_cookie,
                        request.offset,
                        bytes,
                        indirect_state,
                    )
                }) {
                Ok(v) => v,
                Err(e) => {
                    crate::native_signatures::release_signature(signature);
                    return Err(e);
                }
            };
            if arguments.adapter != signature.adapter {
                native_resources::release_indirect_read(arguments);
                crate::native_signatures::release_signature(signature);
                return Err(INVALID);
            }
            let work = IndirectWork {
                buffer_token: arguments.token,
                offset: arguments.offset,
                bytes: arguments.bytes,
                count: request.count,
                stride: signature.stride,
                ..IndirectWork::default()
            };
            Ok((
                IndirectRecording {
                    signature,
                    arguments,
                },
                work,
            ))
        })();
        match retained {
            Ok((owners, work)) => {
                let command = candidate
                    .as_mut()
                    .expect("genuine indirect owns compute snapshot");
                command.indirect = Some(owners);
                command.indirect_work = work;
            }
            Err(status) => {
                if let Some(command) = candidate {
                    release_compute_recording(command);
                }
                binding_failed(index);
                return status;
            }
        }
    }
    // Public compute commands use the same growable generation-owned history
    // as draws and fixed-function clears. The private single-dispatch ABI keeps
    // its original retained current bindings and execution contract.
    let memory=if let Some(command)=candidate.take(){
        let node=GraphicsRecording{next:0,active_query_next:0,work:GraphicsWork{pipeline:command.pipeline.owner() as u64,kind:COMPUTE_DISPATCH,dispatch:command.arguments,root_constants:command.constants,indirect:command.indirect_work,..GraphicsWork::default()},pipeline:Some(PipelineBinding::Compute(command.pipeline)),root:Some(command.root),target:None,extra_targets:[const{None};7],depth:None,index:None,query:None,destination_write:None,image_clear:None,copy:None,texture_upload:None,image_state:0,copy_source_image:None,predicate_source:None,indirect:command.indirect,stream_output:[const{None};4],vertices:VertexBindings::new(),cbvs:command.cbvs};
        let memory=unsafe{ql_dx12_native_recording_allocate(core::mem::size_of::<GraphicsRecording>())} as *mut GraphicsRecording;
        if memory.is_null(){release_graphics_recording(node);binding_failed(index);return NO_MEMORY;}unsafe{memory.write(node);}memory
    }else{core::ptr::null_mut()};
    let committed=native_objects::with_device_admission(device,device_cookie,||{
        let list=unsafe{&mut (*REGISTRY.0.get()).lists[index]};
        assert!(list.cookie==cookie && list.operating && list.phase==Phase::Recording);
        if !memory.is_null(){list.graphics_stream.append(memory as usize);}
        list.dispatch_arguments=arguments;list.dispatched=true;list.operating=false;Ok(())
    });
    match committed{Ok(())=>0,Err(status)=>{if !memory.is_null(){release_graphics_recording(unsafe{memory.read()});unsafe{ql_dx12_native_recording_free(memory.cast());}}binding_failed(index);status}}
}

/// Start a fresh recording without resetting its Vulkan allocator pool. Closed
/// and pending recordings retain independent lifetime leases. Candidate ownership
/// is acquired before the final identity/epoch check, so failure leaves the old
/// recording unchanged even if a concurrent observation completes its GPU work.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_command_list_reset(
    storage: usize,
    cookie: u64,
    allocator: usize,
    allocator_cookie: u64,
    slot: u32,
    id: u64,
) -> i32 {
    if slot != RESET_SLOT {
        return INVALID;
    }
    let snapshot = with_registry(|registry| {
        let index = registry.list(storage, cookie).ok_or(INVALID)?;
        let list = &registry.lists[index];

        if list.operating || list.bundle_readers!=0 {
            return Err(BUSY);
        }
        if !matches!(list.phase, Phase::Closed | Phase::Pending | Phase::Complete) {
            return Err(INVALID);
        }
        Ok((
            index,
            list.generation,
            list.kind,
            list.device,
            list.device_cookie,
            list.bundle,
        ))
    });
    let (index, generation, kind, device, device_cookie,bundle) = match snapshot {
        Ok(snapshot) => snapshot,
        Err(status) => return status,
    };
    let retained = if bundle{native_objects::retain_bundle_allocator(device,device_cookie,allocator,allocator_cookie)}else{match kind {
        Kind::Copy => native_objects::retain_copy_allocator(
            device,
            device_cookie,
            allocator,
            allocator_cookie,
        ),
        Kind::Compute => native_objects::retain_compute_allocator(
            device,
            device_cookie,
            allocator,
            allocator_cookie,
        ),
        Kind::Direct => native_objects::retain_direct_allocator(
            device,
            device_cookie,
            allocator,
            allocator_cookie,
        ),
    }};
    let candidate = match retained {
        Ok(candidate) => candidate,
        Err(status) => return status,
    };
    let association = match native_objects::begin_allocator_recording(&candidate) {
        Ok(association) => association,
        Err(status) => {
            native_objects::release_command_allocator(candidate);
            return status;
        }
    };
    let status = unsafe { ql_dx12_native_parent_status(candidate.adapter) };

    if status < 0 {
        native_objects::end_allocator_recording(association);
        native_objects::release_command_allocator(candidate);
        return status;
    }
    let mut candidate = Some(candidate);
    let mut association = Some(association);
    let committed = native_objects::with_device_admission(device, device_cookie, || {
        // with_device_admission owns the same policy lock used by this registry.
        // Only this pure commit accesses it directly; no nested lock or callback.
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let current = registry.list(storage, cookie).ok_or(INVALID)?;

        if current != index || registry.lists[index].generation != generation {
            return Err(BUSY);
        }
        let list = &registry.lists[index];

        if list.operating || list.bundle_readers!=0 {
            return Err(BUSY);
        }
        if !matches!(list.phase, Phase::Closed | Phase::Pending | Phase::Complete) {
            return Err(INVALID);
        }
        let next_generation = registry.next_generation;
        registry.next_generation = next_generation.checked_add(1).ok_or(NO_MEMORY)?;
        let list = &mut registry.lists[index];
        assert!(
            list.recording.is_none(),
            "closed or pending list ended recording association"
        );
        let previous = take_owners(list);
        // Clear/OM-only promotion belongs to the previous recording. A unified
        // R0 reset must again admit drawing, or a fresh clear, on this list.
        if list.kind == Kind::Direct && list.runtime_error != 0 {
            list.direct_mode = DirectMode::Draw;
            list.raster_arrays.enabled=1;list.direct_flags|=DIRECT_VIEWPORT_SET|DIRECT_SCISSOR_SET;
        }
        list.allocator = candidate.take();
        list.recording = association.take();
        list.phase = Phase::Recording;
        list.generation = next_generation;
        list.id = id;
        Ok(previous)
    });
    match committed {
        Ok(previous) => {
            release_owners(previous);
            0
        }
        Err(status) => {
            native_objects::end_allocator_recording(
                association.expect("failed reset retains candidate association"),
            );
            native_objects::release_command_allocator(
                candidate.expect("failed reset retains candidate lifetime"),
            );
            status
        }
    }
}

/// Metadata only: ID never selects an object or derives generation. Output is
/// published only after exact identity, operation exclusion and length checks.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_command_recording(
    storage: usize,
    cookie: u64,
    bytes: u32,
    output: *mut RecordingInfo,
) -> i32 {
    if output.is_null() || bytes as usize != core::mem::size_of::<RecordingInfo>() {
        return INVALID;
    }
    let report = with_registry(|registry| {
        let index = registry.list(storage, cookie).ok_or(INVALID)?;
        let list = &registry.lists[index];

        if list.operating {
            return Err(BUSY);
        }
        Ok(RecordingInfo {
            version: RECORDING_INFO_VERSION,
            bytes: core::mem::size_of::<RecordingInfo>() as u32,
            recording: u32::from(list.recording.is_some()),
            reserved: 0,
            generation: list.generation,
            id: list.id,
        })
    });
    match report {
        Ok(report) => {
            unsafe { output.write(report) };
            0
        }
        Err(status) => status,
    }
}

fn render_target_work(list: &List) -> Option<RenderTargetWork> {
    let color = list
        .clear
        .as_ref()
        .map_or(ClearColor::default(), |clear| clear.color);
    let work = RenderTargetWork {
        flags: if list.render_target.is_some() {
            RENDER_TARGET_BIND
        } else {
            0
        } | if let Some(clear) = list.clear.as_ref() {
            RENDER_TARGET_CLEAR | clear.depth_stencil_flags
        } else {
            0
        },
        reserved: 0,
        clear_red: color.red,
        clear_green: color.green,
        clear_blue: color.blue,
        clear_alpha: color.alpha,
        rect_count: list.clear.as_ref().map_or(0, |clear| clear.regions.count),
        rectangles: list
            .clear
            .as_ref()
            .map_or([ClearRect::default(); CLEAR_RECT_LIMIT as usize], |clear| {
                clear.regions.rectangles
            }),
    };
    let work = RenderTargetWork {
        flags: work.flags
            | if list
                .clear
                .as_ref()
                .is_some_and(|clear| clear.regions.explicit)
            {
                RENDER_TARGET_CLEAR_RECTS
            } else {
                0
            },
        ..work
    };
    work.supported().then_some(work)
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_render_target_list_size(
    device: usize,
    cookie: u64,
    allocator: usize,
    allocator_cookie: u64,
) -> usize {
    ql_dx12_native_direct_list_size(device, cookie, allocator, allocator_cookie)
}

/// A separate genuine DIRECT recording mode supports one optional explicit OM
/// binding and one optional independent clear. No PSO, root or viewport is needed.
/// At least one operation must be recorded; clear never manufactures a binding.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_render_target_list_create(
    device: usize,
    cookie: u64,
    storage: usize,
    allocator: usize,
    allocator_cookie: u64,
    output: *mut u64,
) -> i32 {
    unsafe {
        create_list(
            device,
            cookie,
            storage,
            allocator,
            allocator_cookie,
            Kind::Direct,
            DirectMode::RenderTarget,
            false,
            output,
        )
    }
}

#[derive(Clone, Copy)]
enum TargetOperation {
    Bind,
    Clear,
}
fn render_target_begin(
    storage: usize,
    cookie: u64,
    operation: TargetOperation,
) -> Result<(usize, usize, u64), i32> {
    with_registry(|registry| {
        let index = registry.list(storage, cookie).ok_or(INVALID)?;
        let list = &mut registry.lists[index];

        if list.operating {
            return Err(BUSY);
        }
        if list.resolve.is_some() {
            return Err(INVALID);
        }
        let duplicate = match operation {
            TargetOperation::Bind => {
                list.render_target.is_some()
                    && !(list.runtime_error != 0 && list.direct_mode == DirectMode::Draw)
            }
            TargetOperation::Clear => list.clear.is_some() && !public_work_stream(list),
        };

        if list.kind != Kind::Direct
            || !(list.direct_mode == DirectMode::RenderTarget
                || (list.direct_mode == DirectMode::Draw
                    && (matches!(operation, TargetOperation::Bind) || list.runtime_error != 0)
                    && (!list.dispatched
                        || list.runtime_error != 0)))
            || list.phase != Phase::Recording
            || duplicate
        {
            if !matches!(list.phase, Phase::Pending | Phase::Complete) {
                list.phase = Phase::Invalid;
            }
            return Err(INVALID);
        }
        list.operating = true;
        Ok((index, list.device, list.device_cookie))
    })
}

// A public clear is an ordered work item, independent of current OM/PSO state.
// Reuse the existing attachment view and rendering payload; the generation owns
// its exact descriptor until actual completion, just like a consumed draw.
fn record_attachment_clear(
    index: usize,
    device: usize,
    device_cookie: u64,
    target: RtvLease,
    color: ClearColor,
    regions: ClearRegions,
    depth_flags: u32,
) -> i32 {
    let mut clear = RenderTargetWork {
        flags: RENDER_TARGET_CLEAR
            | depth_flags
            | if regions.explicit {
                RENDER_TARGET_CLEAR_RECTS
            } else {
                0
            },
        clear_red: color.red,
        clear_green: color.green,
        clear_blue: color.blue,
        clear_alpha: color.alpha,
        ..RenderTargetWork::default()
    };
    for rectangle in &regions.rectangles[..regions.count as usize] {
        if let Some(rectangle) = rectangle.clipped(target.extent()) {
            clear.rectangles[clear.rect_count as usize] = rectangle;
            clear.rect_count += 1;
        }
    }
    let work = GraphicsWork {
        kind: ATTACHMENT_CLEAR,
        target: target.owner() as u64,
        attachment_clear: clear,
        ..GraphicsWork::default()
    };
    let command = GraphicsRecording {
        next: 0,active_query_next:0,
        pipeline: None,
        root: None,
        target: Some(target),
        extra_targets: [const { None }; 7],
        depth: None,
        index: None,
        work,
        query: None,
        destination_write: None,
        image_clear: None,
        copy: None,
        texture_upload:None,image_state:0,copy_source_image:None,predicate_source:None,
        indirect: None,
        stream_output: [const { None }; 4],
        vertices: VertexBindings::new(),
        cbvs: CbvBindings::new(),
    };
    let memory =
        unsafe { ql_dx12_native_recording_allocate(core::mem::size_of::<GraphicsRecording>()) }
            as *mut GraphicsRecording;
    if memory.is_null() {
        release_graphics_recording(command);
        binding_failed(index);
        return NO_MEMORY;
    }
    unsafe {
        memory.write(command);
    }
    let result = native_objects::with_device_admission(device, device_cookie, || {
        let list = unsafe { &mut (*REGISTRY.0.get()).lists[index] };
        assert!(
            list.operating
                && public_work_stream(list)
                && list.kind == Kind::Direct
                && list.phase == Phase::Recording
        );
        list.graphics_stream.append(memory as usize);
        list.dispatched = true;
        list.operating = false;
        Ok(())
    });
    match result {
        Ok(()) => 0,
        Err(e) => {
            release_graphics_recording(unsafe { memory.read() });
            unsafe {
                ql_dx12_native_recording_free(memory.cast());
            }
            binding_failed(index);
            e
        }
    }
}
fn record_render_target(
    storage: usize,
    cookie: u64,
    address: usize,
    clear: Option<(ClearColor, ClearRegions)>,
    depth_stencil_flags: u32,
) -> i32 {
    let operation = if clear.is_some() {
        TargetOperation::Clear
    } else {
        TargetOperation::Bind
    };
    let (index, device, device_cookie) = match render_target_begin(storage, cookie, operation) {
        Ok(owner) => owner,
        Err(status) => return status,
    };
    let target = match if depth_stencil_flags != 0 {
        native_descriptors::retain_dsv(device, device_cookie, address)
    } else {
        native_descriptors::retain_rtv(device, device_cookie, address)
    } {
        Ok(target) => target,
        Err(status) => {
            binding_failed(index);
            return status;
        }
    };
    if let Some((color, _)) = clear
        && !with_registry(|r|public_work_stream(&r.lists[index]))
        && depth_stencil_flags == 0
        && target.format() != native_images::IMAGE_FORMAT_RGBA16_FLOAT
        && !color.within(0.0..=1.0)
    {
        native_descriptors::release_rtv(target);
        binding_failed(index);
        return INVALID;
    }
    if depth_stencil_flags & RENDER_TARGET_STENCIL_CLEAR != 0
        && !native_images::supported_stencil_format(target.format())
    {
        native_descriptors::release_rtv(target);
        binding_failed(index);
        return INVALID;
    }
    if (depth_stencil_flags & RENDER_TARGET_DEPTH_CLEAR != 0
        && target.read_only_flags() & native_descriptors::READ_ONLY_DEPTH != 0)
        || (depth_stencil_flags & RENDER_TARGET_STENCIL_CLEAR != 0
            && target.read_only_flags() & native_descriptors::READ_ONLY_STENCIL != 0)
    {
        native_descriptors::release_rtv(target);
        binding_failed(index);
        return INVALID;
    }
    if let Some((color,regions))=clear && with_registry(|r|public_work_stream(&r.lists[index])) {
        if target.is_null(){
            native_descriptors::release_rtv(target);
            let result=native_objects::with_device_admission(device,device_cookie,||{
                unsafe{(*REGISTRY.0.get()).lists[index].operating=false;}Ok(())
            });
            if result.is_err(){binding_failed(index);}
            return result.map(|()|0).unwrap_or_else(|status|status);
        }
        return record_attachment_clear(index,device,device_cookie,target,color,regions,depth_stencil_flags);
    }
    let status = unsafe { ql_dx12_native_parent_status(target.adapter()) };
    let mut candidate = Some(target);

    if status < 0 {
        native_descriptors::release_rtv(candidate.expect("failed selected admission retains RTV"));
        binding_failed(index);
        return status;
    }
    let committed = native_objects::with_device_admission(device, device_cookie, || {
        // Operating pins exact list identity while the native fault check and
        // pure command-registry commit share the one common policy lock.
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let list = &mut registry.lists[index];
        let target = candidate.take().expect("unique candidate RTV");

        let mut previous = (None, None, [const { None }; 7]);
        if let Some((color, regions)) = clear {
            // This is the unified runtime's bounded clear path. Existing
            // private draw recordings remain draw-only. Bound unused state
            // retains its owners but does not create an invented draw.
            if list.direct_mode == DirectMode::Draw {
                assert!(list.runtime_error != 0 && !list.dispatched);
                list.direct_mode = DirectMode::RenderTarget;
            }
            let mut clipped = ClearRegions {
                explicit: regions.explicit,
                ..ClearRegions::default()
            };
            for rectangle in &regions.rectangles[..regions.count as usize] {
                if let Some(rectangle) = rectangle.clipped(target.extent()) {
                    clipped.rectangles[clipped.count as usize] = rectangle;
                    clipped.count += 1;
                }
            }
            assert!(list.clear.is_none(), "one explicit clear per recording");
            list.clear = Some(ClearRecording {
                target,
                depth_stencil_flags,
                color,
                regions: clipped,
            });
        } else {
            previous.0 = core::mem::replace(&mut list.render_target, Some(target));
            previous.1 = list.depth_target.take();
            previous.2 = core::mem::replace(&mut list.extra_render_targets, [const { None }; 7]);
        }
        list.operating = false;
        Ok(previous)
    });
    match committed {
        Ok((color, depth, extras)) => {
            release_extra_targets(extras);
            if let Some(d) = depth {
                native_descriptors::release_rtv(d);
            }
            if let Some(c) = color {
                native_descriptors::release_rtv(c);
            }
            0
        }
        Err(status) => {
            native_descriptors::release_rtv(
                candidate.expect("failed native admission retains RTV"),
            );
            binding_failed(index);
            status
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_render_target_bind(
    storage: usize,
    cookie: u64,
    address: usize,
) -> i32 {
    record_render_target(storage, cookie, address, None, 0)
}

/// C snapshots genuine scalar/rectangle input; Rust clips signed rectangles to
/// the supported view extent, dropping empty/inverted/outside rectangles. An
/// explicit list with no remaining rectangles stays a no-op, never a full clear.
/// This pointer is valid/aligned for the call only; no caller pointer survives
/// recording. The explicit clear target owns a reference independent of OM.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_render_target_clear(
    storage: usize,
    cookie: u64,
    address: usize,
    color: *const ClearColor,
    rect_count: u32,
    rectangles: *const ClearRect,
) -> i32 {
    if color.is_null() || rect_count > CLEAR_RECT_LIMIT || (rect_count != 0 && rectangles.is_null())
    {
        return INVALID;
    }
    let color = unsafe { color.read() };

    let public=with_registry(|r|r.list(storage,cookie).is_some_and(|i|public_work_stream(&r.lists[i])));
    if !public && !color.within(HALF_FLOAT_FINITE_RANGE) {
        return INVALID;
    }
    let mut regions = ClearRegions {
        explicit: rect_count != 0,
        count: rect_count,
        ..ClearRegions::default()
    };
    for index in 0..rect_count as usize {
        regions.rectangles[index] = unsafe { rectangles.add(index).read() };
    }
    record_render_target(storage, cookie, address, Some((color, regions)), 0)
}

/// Genuine DIRECT transition prerequisite. Two explicit callbacks must form
/// RENDER_TARGET -> COPY_SOURCE/COPY_DEST -> RENDER_TARGET on one initialized
/// image, as selected by the genuine transition/readback/upload bundle.
/// The subset never persists an intermediate resource state across submissions.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_image_transition_list_create(
    device: usize,
    cookie: u64,
    storage: usize,
    allocator: usize,
    allocator_cookie: u64,
    output: *mut u64,
) -> i32 {
    unsafe {
        create_list(
            device,
            cookie,
            storage,
            allocator,
            allocator_cookie,
            Kind::Direct,
            DirectMode::ImageTransition,
            false,
            output,
        )
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_image_transition_record(
    storage: usize,
    cookie: u64,
    resource: usize,
    resource_cookie: u64,
    subresource: u32,
    before: u32,
    after: u32,
) -> i32 {
    if before==after{return INVALID;}
    if with_registry(|r|r.list(storage,cookie).is_some_and(|i|public_work_stream(&r.lists[i]))){
        return ql_dx12_native_sampled_image_transition_record(storage,cookie,resource,resource_cookie,subresource,before,after);
    }

    let persistent_boundary=with_registry(|registry|registry.list(storage,cookie).is_some_and(|index|{
        let list=&registry.lists[index];list.runtime_error!=0 && image_recording_base(list) && list.image_transition.is_none() && matches!(before,native_resources::COPY_SOURCE|native_resources::COPY_DEST)
    }));
    if persistent_boundary{return ql_dx12_native_sampled_image_transition_record(storage,cookie,resource,resource_cookie,subresource,before,after);}
    let paired = with_registry(|registry| {
        registry.list(storage, cookie).is_some_and(|index| {
            let list = &registry.lists[index];
            list.direct_mode == DirectMode::ImageCopy
                || (list.runtime_error != 0
                    && list.image_transition.as_ref().is_some_and(|entry| {
                        !entry.closed
                            && entry.upload.is_none()
                            && entry.readback.is_none()
                            && entry.resource != resource
                            && matches!(
                                after,
                                native_resources::COPY_SOURCE | native_resources::COPY_DEST
                            )
                    }))
        })
    });
    if paired {
        return image_copy_transition(
            storage,
            cookie,
            resource,
            resource_cookie,
            subresource,
            before,
            after,
        );
    }
    let owned = with_registry(|registry| {
        let index = registry.list(storage, cookie).ok_or(INVALID)?;
        let list = &mut registry.lists[index];
        if list.operating {
            return Err(BUSY);
        }
        if !image_queue_states(list,before,after) || list.copy.is_some(){return Err(INVALID);}
        // The genuine unified runtime list starts draw-capable. Its first
        // supported image barrier selects the existing retained transaction;
        // unrelated private workflows keep their original mode contracts.
        if matches!(list.kind,Kind::Direct|Kind::Copy)
            && list.runtime_error != 0
            && image_recording_base(list)
            && list.phase == Phase::Recording
            && !list.dispatched
            && list.image_transition.is_none()
        {
            if after == native_resources::COPY_SOURCE {
                list.direct_mode = DirectMode::ImageTransition;
            } else if after == native_resources::COPY_DEST {
                list.direct_mode = DirectMode::ImageUpload;
            }
        }
        if !matches!(list.kind,Kind::Direct|Kind::Copy)
            || !matches!(
                list.direct_mode,
                DirectMode::ImageTransition | DirectMode::ImageReadback | DirectMode::ImageUpload
            )
            || list.phase != Phase::Recording
        {
            return Err(INVALID);
        }
        let copy_state = if list.direct_mode == DirectMode::ImageUpload {
            native_resources::COPY_DEST
        } else {
            native_resources::COPY_SOURCE
        };
        let closing = if let Some(transition) = &list.image_transition {
            if transition.closed
                || (list.direct_mode == DirectMode::ImageReadback && transition.readback.is_none())
                || (list.direct_mode == DirectMode::ImageUpload && transition.upload.is_none())
                || transition.resource != resource
                || transition.cookie != resource_cookie
                || transition_layer(&transition.image, subresource) != Some(transition.layer)
                || before != copy_state
                || (list.runtime_error==0 && after != native_images::IMAGE_STATE_RENDER_TARGET)
                || !transition.image.supports_state(after)
                || (list.runtime_error==0 && !whole_image_range(transition) && after!=transition.boundary_state)
            {
                return Err(INVALID);
            }
            true
        } else {
            if (list.runtime_error==0 && before != native_images::IMAGE_STATE_RENDER_TARGET) || after != copy_state {
                return Err(INVALID);
            }
            false
        };
        list.operating = true;
        Ok((index, list.device, list.device_cookie, closing))
    });
    let (index, device, device_cookie, closing) = match owned {
        Ok(owned) => owned,
        Err(status) => return status,
    };
    let mut candidate = if closing {
        None
    } else {
        match native_images::retain_initialized_image(
            device,
            device_cookie,
            resource,
            resource_cookie,
        ) {
            Ok(image) => Some(image),
            Err(status) => {
                binding_failed(index);
                return status;
            }
        }
    };
    if candidate
        .as_ref()
        .is_some_and(|image| image.is_depth() || !image.supports_state(before))
    {
        native_images::release_initialized_image(candidate.take().expect("retained depth image"));
        binding_failed(index);
        return INVALID;
    }
    let layer = if let Some(image) = &candidate {
        match transition_layer(image, subresource) {
            Some(layer) => layer,
            None => {
                native_images::release_initialized_image(
                    candidate.take().expect("unique initialized image"),
                );
                binding_failed(index);
                return INVALID;
            }
        }
    } else {
        0 // The existing transition already admits the identical layer or range.
    };
    let adapter = if let Some(image) = &candidate {
        image.adapter()
    } else {
        with_registry(|registry| {
            registry.lists[index]
                .image_transition
                .as_ref()
                .expect("pinned transition")
                .image
                .adapter()
        })
    };
    let status = unsafe { ql_dx12_native_parent_status(adapter) };
    if status < 0 {
        if let Some(image) = candidate {
            native_images::release_initialized_image(image);
        }
        binding_failed(index);
        return status;
    }
    let committed = native_objects::with_device_admission(device, device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let list = &mut registry.lists[index];
        if closing {
            let transition=list.image_transition.as_mut().expect("exact closing transition");transition.closed=true;transition.final_state=after;
        } else {
            list.image_transition = Some(ImageTransitionRecording {
                copy_state: after,boundary_state:before,final_state:if list.runtime_error!=0{after}else{before},
                image: candidate.take().expect("unique initialized image"),
                resource,
                cookie: resource_cookie,
                layer,
                closed: false,
                readback: None,
                upload: None,
            });
        }
        list.operating = false;
        Ok(())
    });
    match committed {
        Ok(()) => 0,
        Err(status) => {
            if let Some(image) = candidate {
                native_images::release_initialized_image(image);
            }
            binding_failed(index);
            status
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_image_readback_list_create(
    device: usize,
    cookie: u64,
    storage: usize,
    allocator: usize,
    allocator_cookie: u64,
    output: *mut u64,
) -> i32 {
    unsafe {
        create_list(
            device,
            cookie,
            storage,
            allocator,
            allocator_cookie,
            Kind::Direct,
            DirectMode::ImageReadback,
            false,
            output,
        )
    }
}

/// Genuine R0 copy inputs are scalar snapshots. This operation only fits between
/// the explicit opening and closing barriers on the exact same initialized image.
/// The READBACK lease excludes other GPU writers and prevents retirement until
/// actual owners release it. Private Map remains excluded; genuine public
/// coherent READBACK maps retain an independent address and require application
/// synchronization with actual completion before CPU reads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_image_readback_record(
    storage: usize,
    cookie: u64,
    source: usize,
    source_cookie: u64,
    destination: usize,
    destination_cookie: u64,
    footprint: *const ImageReadbackFootprint,
) -> i32 {
    if footprint.is_null() {
        return INVALID;
    }
    let footprint = unsafe { footprint.read() };
    let bytes = match footprint.byte_extent() {
        Some(bytes) => bytes,
        None => return INVALID,
    };
    if with_registry(|r|r.list(storage,cookie).is_some_and(|i|public_work_stream(&r.lists[i]))){
        return record_texture_transfer(storage,cookie,source,source_cookie,destination,destination_cookie,footprint,false,0);
    }
    if let Err(status)=prepare_initial_image_transfer(storage,cookie,source,source_cookie,footprint.source_subresource,native_resources::COPY_SOURCE){return status;}
    let owned = with_registry(|registry| {
        let index = registry.list(storage, cookie).ok_or(INVALID)?;
        let list = &mut registry.lists[index];
        if list.operating {
            return Err(BUSY);
        }
        if !matches!(list.kind,Kind::Direct|Kind::Copy)
            || !(list.direct_mode == DirectMode::ImageReadback
                || (list.runtime_error != 0 && list.direct_mode == DirectMode::ImageTransition))
            || list.phase != Phase::Recording
        {
            return Err(INVALID);
        }
        let transition = list.image_transition.as_ref().ok_or(INVALID)?;
        if transition.closed
            || transition.readback.is_some()
            || transition.resource != source
            || transition.cookie != source_cookie
            || !transition.covers_layer(footprint.source_subresource)
            || transition.image.sample_count() != 1
            || !native_images::footprint_format(transition.image.format(),footprint.format)
            || transition.image.subresource_extent(footprint.source_subresource) != Some((footprint.width,footprint.height,footprint.depth))
        {
            return Err(INVALID);
        }
        let adapter = transition.image.adapter();
        // A barrier-only COPY_SOURCE transaction remains valid. Only an
        // admitted copy selects the stricter readback workflow for Close.
        list.direct_mode = DirectMode::ImageReadback;
        list.operating = true;
        Ok((
            index,
            list.device,
            list.device_cookie,
            adapter,
            list.runtime_error != 0,
        ))
    });
    let (index, device, device_cookie, adapter, public_write) = match owned {
        Ok(owned) => owned,
        Err(status) => return status,
    };
    let buffer = match native_resources::retain_readback(
        device,
        device_cookie,
        destination,
        destination_cookie,
        footprint.offset,
        bytes,
        public_write,
    ) {
        Ok(buffer) => buffer,
        Err(status) => {
            binding_failed(index);
            return status;
        }
    };
    let status = if buffer.adapter() == adapter {
        unsafe { ql_dx12_native_parent_status(adapter) }
    } else {
        INVALID
    };
    if status < 0 {
        native_resources::release_readback(buffer);
        binding_failed(index);
        return status;
    }
    let mut candidate = Some(buffer);
    let committed = native_objects::with_device_admission(device, device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let list = &mut registry.lists[index];
        list.image_transition
            .as_mut()
            .expect("pinned exact open image transition")
            .readback = Some(ImageReadbackRecording {
            buffer: candidate.take().expect("unique exact readback owner"),
            footprint,
        });
        list.operating = false;
        Ok(())
    });
    match committed {
        Ok(()) => 0,
        Err(status) => {
            native_resources::release_readback(
                candidate.expect("failed publication retains readback"),
            );
            binding_failed(index);
            status
        }
    }
}

fn graphics_targets_match(list: &List, pipeline: &PipelineBinding) -> bool {
    if list.runtime_error == 0 {
        return list
            .render_target
            .as_ref()
            .is_some_and(|target| pipeline.matches_rtv(target));
    }
    let PipelineBinding::Graphics(pipeline) = pipeline else {
        return false;
    };
    if pipeline.rasterizer_discard(){return true;}
    let count = pipeline.render_target_count() as usize;
    let formats = pipeline.render_target_formats();
    if count>8 {
        return false;
    }
    for i in 0..8 {
        let target = if i == 0 {
            list.render_target.as_ref()
        } else {
            list.extra_render_targets[i - 1].as_ref()
        };
        if i < count {
            if target.is_some_and(|target| {
                target.format() != formats[i] || target.sample_count() != pipeline.sample_count()
            }) {
                return false;
            }
        } else if target.is_some() {
            return false;
        }
    }
    true
}
fn graphics_ready(list: &List) -> bool {
    let discard=matches!(list.pipeline.as_ref(),Some(PipelineBinding::Graphics(p)) if p.rasterizer_discard());
    list.direct_mode == DirectMode::Draw
        && (if discard{list.direct_flags&DIRECT_TOPOLOGY_SET!=0}else{list.direct_flags==DIRECT_COMPLETE_STATE && (list.raster_arrays.enabled!=0 || list.direct_state.supported())})
        && list
            .pipeline
            .as_ref()
            .zip(list.root.as_ref())
            .is_some_and(|(pipeline, root)| {
                (list.runtime_error!=0 || (root.plan().words==0 && matches!(pipeline,PipelineBinding::Graphics(p) if p.vertex_requirements().slots==0)))
                    && (if list.runtime_error != 0 {
                        unsafe { root.matches_pipeline_locked(pipeline.root_identity()) }
                    } else {
                        pipeline.root_identity() == root.identity()
                    })
                    && pipeline.matches_topology(list.direct_topology)
                    && graphics_targets_match(list, pipeline)
                    && (discard || pipeline.matches_dsv(list.depth_target.as_ref(),list.runtime_error!=0))
            })
}

fn genuine_draw_list(storage: usize, cookie: u64) -> bool {
    with_registry(|registry| {
        registry.list(storage, cookie).is_some_and(|i| {
            let list = &registry.lists[i];
            list.runtime_error != 0 && list.direct_mode == DirectMode::Draw
        })
    })
}
fn record_graphics_command(
    storage: usize,
    cookie: u64,
    arguments: DrawArguments,
    indexed: Option<IndexedArguments>,
    indirect: Option<IndirectRequest>,
) -> i32 {
    let (slot, device, device_cookie) = match binding_begin(storage, cookie, Kind::Direct) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let snapshot = with_registry(|registry| {
        let list = &registry.lists[slot];
        if !graphics_ready(list) || (indirect.is_some() && list.runtime_error == 0) {
            return Err(INVALID);
        }
        if list.graphics_stream.count == u32::MAX {
            return Err(NO_MEMORY);
        }
        let pipeline = match list.pipeline.as_ref() {
            Some(PipelineBinding::Graphics(p)) => p,
            _ => return Err(INVALID),
        };
        let required = pipeline.vertex_requirements();
        let mut vertices = [VertexViewInput::default(); 32];
        for slot in 0..32 {
            if required.slots & (1u32 << slot) == 0 {
                continue;
            }
            let Some(binding) = list.vertex_bindings.find(slot as u32) else {
                continue; // Snapshot an explicit consumed null binding below.
            };
            let Some(range) = binding.range.as_ref() else {
                continue;
            };
            let state = buffer_use_state_for(list,range.resource,range.resource_cookie,native_resources::VERTEX_BUFFER).unwrap_or(range.initial);
            if !native_resources::buffer_state_allows(
                range.kind,
                state,
                native_resources::VERTEX_BUFFER,
            ) {
                return Err(INVALID);
            }
            let alignment = u64::from(required.alignment[slot]);
            if binding.work.offset % alignment != 0 || u64::from(binding.work.stride) % alignment != 0 {
                return Err(NO_INTERFACE);
            }
            let stride = u64::from(binding.work.stride);
            let extent = u64::from(required.bytes[slot]);
            if stride != 0 && stride < extent {
                return Err(NO_INTERFACE);
            }
            // The selected device requires and enables robustBufferAccess2.
            // Exact bound views, not allocation padding, govern all indexed and
            // non-indexed GPU fetches. GPU-written indices must never be read
            // back or guessed at recording time; out-of-range attributes read
            // zero through Vulkan's real vertex-input robustness contract.
            vertices[slot] = VertexViewInput {
                address: range.address,
                bytes: binding.work.bytes as u32,
                stride: binding.work.stride,
            };
        }
        let index = if let Some(args) = indexed {
            let binding = list.index_binding.as_ref().ok_or(INVALID)?;
            let range = &binding.range;
            let state = buffer_use_state_for(list,range.resource,range.resource_cookie,native_resources::INDEX_BUFFER).unwrap_or(range.initial);
            if !native_resources::buffer_state_allows(
                range.kind,
                state,
                native_resources::INDEX_BUFFER,
            ) || u64::from(args.first_index)
                .checked_add(u64::from(args.count))
                .and_then(|end| end.checked_mul(index_stride(binding.format)?))
                .is_none_or(|bytes| bytes > range.bytes)
            {
                return Err(INVALID);
            }
            Some((range.address, range.bytes, binding.format))
        } else {
            None
        };
        let mut targets = [0usize; 8];
        let discard=pipeline.rasterizer_discard();
        targets[0] = if discard{0}else{list.render_target.as_ref().map_or(0,RtvLease::caller_address)};
        for i in 0..7 {
            targets[i + 1] = if discard{0}else{list.extra_render_targets[i]
                .as_ref()
                .map_or(0, RtvLease::caller_address)};
        }
        Ok((
            pipeline.caller_identity(),
            list.root.as_ref().unwrap().caller_identity(),
            targets,
            if discard{None}else{list.depth_target.as_ref().map(|d| d.caller_address())},
            index,
            vertices,
            required.slots,
            snapshot_cbvs(list, &pipeline.buffers)?,
            indirect.map(|request| buffer_use_state_for(list,request.buffer,request.buffer_cookie,native_resources::INDIRECT_ARGUMENT)),
            indirect.and_then(|_|list.index_binding.as_ref().map(|binding|{
                let range=&binding.range;
                (range.address,range.bytes,binding.format,native_resources::buffer_state_allows(range.kind,buffer_use_state_for(list,range.resource,range.resource_cookie,native_resources::INDEX_BUFFER).unwrap_or(range.initial),native_resources::INDEX_BUFFER))
            })),
            GraphicsWork {
                topology: list.direct_topology,
                state: if discard{DirectState::capture()}else{list.direct_state},
                raster:if discard{RasterArrays::default()}else{list.raster_arrays},
                arguments,
                constants: list.blend_constants,
                root_constants: snapshot_root_constants(list,&pipeline.buffers)?,
                ..GraphicsWork::default()
            },
        ))
    });
    let (
        pipeline,
        root,
        target,
        depth,
        index,
        vertices,
        vertex_slots,
        cbv_snapshots,
        indirect_state,
        indirect_index,
        work,
    ) = match snapshot {
        Ok(v) => v,
        Err(e) => {
            binding_failed(slot);
            return e;
        }
    };
    let so_views=with_registry(|r|r.lists[slot].so_views);
    let mut candidate = GraphicsRecording {
        next: 0,active_query_next:0,
        pipeline: None,
        root: None,
        target: None,
        extra_targets: [const { None }; 7],
        depth: None,
        index: None,
        work,
        query: None,
        destination_write: None,
        image_clear:None,copy:None,texture_upload:None,image_state:0,copy_source_image:None,predicate_source:None,
        indirect: None,
        stream_output:[const{None};4],
        vertices: VertexBindings::new(),
        cbvs: CbvBindings::new(),
    };
    let retained = (|| -> Result<(), i32> {
        if let Some(request) = indirect {
            if request.count_buffer != 0 || request.count_cookie != 0 {
                return Err(NO_INTERFACE);
            }
            let _ignored_count_offset = request.count_offset; // No count buffer: the offset is unconsumed.
            if indexed.is_some() {
                return Err(INVALID);
            }
            let signature = crate::native_signatures::retain_signature(
                device,
                device_cookie,
                request.signature,
                request.signature_cookie,
            )?;
            if signature.kind > 1 {
                crate::native_signatures::release_signature(signature);
                return Err(NO_INTERFACE);
            }
            let index_snapshot=if signature.kind==1 {
                match indirect_index {
                    Some((address,bytes,format,true))=>Some((address,bytes,format)),
                    _=>{crate::native_signatures::release_signature(signature);return Err(INVALID);}
                }
            }else{None};
            let bytes = u64::from(request.count)
                .checked_mul(u64::from(signature.stride))
                .ok_or(INVALID);
            let arguments = match bytes.and_then(|bytes| {
                native_resources::retain_indirect_read(
                    device,
                    device_cookie,
                    request.buffer,
                    request.buffer_cookie,
                    request.offset,
                    bytes,
                    indirect_state.flatten(),
                )
            }) {
                Ok(v) => v,
                Err(e) => {
                    crate::native_signatures::release_signature(signature);
                    return Err(e);
                }
            };
            if arguments.adapter != signature.adapter {
                native_resources::release_indirect_read(arguments);
                crate::native_signatures::release_signature(signature);
                return Err(INVALID);
            }
            candidate.work.kind = if index_snapshot.is_some(){INDIRECT_INDEXED_DRAW}else{INDIRECT_DRAW};
            candidate.work.indirect = IndirectWork {
                buffer_token: arguments.token,
                offset: arguments.offset,
                bytes: arguments.bytes,
                count: request.count,
                stride: signature.stride,
                ..IndirectWork::default()
            };
            candidate.indirect = Some(IndirectRecording {
                signature,
                arguments,
            });
            if let Some((address,bytes,format))=index_snapshot {
                let range=native_resources::retain_buffer_range(device,device_cookie,address,bytes)?;
                candidate.work.indexed=IndexedWork{buffer_token:range.token,offset:range.offset,bytes:range.bytes,format,..IndexedWork::default()};
                candidate.index=Some(IndexBinding{range,format});
            }
        }
        candidate.pipeline = Some(PipelineBinding::Graphics(native_pipelines::retain_graphics_pipeline(
            device,
            device_cookie,
            pipeline.0,
            pipeline.1,
        )?));
        candidate.root = Some(native_shaders::retain_empty_root_binding(
            device,
            device_cookie,
            root.0,
            root.1,
        )?);
        if target[0]!=0{candidate.target = Some(native_descriptors::retain_rtv(device,device_cookie,target[0])?);}
        for i in 0..7 {
            if target[i + 1] != 0 {
                candidate.extra_targets[i] = Some(native_descriptors::retain_rtv(
                    device,
                    device_cookie,
                    target[i + 1],
                )?);
            }
        }
        if let Some(depth) = depth {
            candidate.depth = Some(native_descriptors::retain_dsv(
                device,
                device_cookie,
                depth,
            )?);
        }
        if let Some((address, bytes, format)) = index {
            candidate.index = Some(IndexBinding {
                range: native_resources::retain_buffer_range(device, device_cookie, address, bytes)?,
                format,
            });
        }
        for slot in 0..32 {
            if vertex_slots & (1u32 << slot) != 0 {
                candidate.vertices.append(retain_vertex_binding(
                    device,
                    device_cookie,
                    slot as u32,
                    vertices[slot],
                )?);
            }
        }
        let capture_mask=unsafe{ql_dx12_vk_graphics_capture_mask(candidate.pipeline.as_ref().unwrap().owner())};
        for (i,view) in so_views.into_iter().enumerate(){if view.address!=0 && capture_mask&(1u32<<i)!=0 {
            let capture=retain_stream_output(slot,device,device_cookie,view)?;
            candidate.work.so_mask|=1u32<<i;candidate.work.stream_output[i]=StreamOutputWork{buffer_token:capture.data.token,offset:capture.data.offset,bytes:capture.data.bytes,counter_token:capture.counter.token,counter_offset:capture.counter.offset};candidate.stream_output[i]=Some(capture);
        }}
        candidate.cbvs = retain_cbv_snapshots(device, device_cookie, cbv_snapshots)?;
        Ok(())
    })();
    if let Err(status) = retained {
        release_graphics_recording(candidate);
        binding_failed(slot);
        return status;
    }
    candidate.work.root_constants.cbv_head = candidate.cbvs.head as u64;
    candidate.work.root_constants.cbv_count = candidate.cbvs.count;
    candidate.work.vertex_head = candidate.vertices.head as u64;
    candidate.work.vertex_count = candidate.vertices.count;
    candidate.work.pipeline = candidate.pipeline.as_ref().unwrap().owner() as u64;
    candidate.work.target = candidate.target.as_ref().map_or(0,|t|t.owner() as u64);
    candidate.work.depth_target = candidate.depth.as_ref().map_or(0, |d| d.owner() as u64);
    candidate.work.target_count = match candidate.pipeline.as_ref().unwrap(){
        PipelineBinding::Graphics(p) if !p.rasterizer_discard()=>p.render_target_count(),_=>0,
    };
    for i in 0..7 {
        if let Some(target) = candidate.extra_targets[i].as_ref() {
            candidate.work.targets_tail[i] = target.owner() as u64;
        }
    }
    if let Some(args) = indexed {
        let binding = candidate.index.as_ref().unwrap();
        candidate.work.kind = 1;
        candidate.work.indexed = IndexedWork {
            buffer_token: binding.range.token,
            offset: binding.range.offset,
            bytes: binding.range.bytes,
            format: binding.format,
            count: args.count,
            instances: args.instances,
            first_index: args.first_index,
            base_vertex: args.base_vertex,
            first_instance: args.first_instance,
            ..IndexedWork::default()
        };
    }
    let memory =
        unsafe { ql_dx12_native_recording_allocate(core::mem::size_of::<GraphicsRecording>()) }
            as *mut GraphicsRecording;
    if memory.is_null() {
        release_graphics_recording(candidate);
        binding_failed(slot);
        return NO_MEMORY;
    }
    unsafe {
        memory.write(candidate);
    }
    let committed = native_objects::with_device_admission(device, device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let list = &mut registry.lists[slot];
        assert!(list.operating && list.phase == Phase::Recording && list.cookie == cookie);
        list.graphics_stream.append(memory as usize);
        list.dispatched = true;
        list.operating = false;
        Ok(())
    });
    match committed {
        Ok(()) => 0,
        Err(status) => {
            release_graphics_recording(unsafe { memory.read() });
            unsafe {
                ql_dx12_native_recording_free(memory.cast());
            }
            binding_failed(slot);
            status
        }
    }
}
/// Genuine draws append independent immutable consumed snapshots. Private
/// version1 retains its original fixed triangle and frozen binding contract.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_draw_record(
    storage: usize,
    cookie: u64,
    vertices: u32,
    instances: u32,
    first_vertex: u32,
    first_instance: u32,
) -> i32 {
    if genuine_draw_list(storage, cookie) {
        return record_graphics_command(
            storage,
            cookie,
            DrawArguments {
                vertices,
                instances,
                first_vertex,
                first_instance,
            },
            None,
            None,
        );
    }
    direct_state_commit(storage, cookie, |list| {
        if list.direct_mode != DirectMode::Draw
            || (list.runtime_error == 0
                && (vertices != DRAW_VERTEX_COUNT
                    || instances != DRAW_INSTANCE_COUNT
                    || first_vertex != 0
                    || first_instance != 0))
            || list.direct_flags != DIRECT_COMPLETE_STATE
            || !(list.raster_arrays.enabled!=0 || list.direct_state.supported())
            || !graphics_ready(list)
        {
            return Err(INVALID);
        }
        list.draw_arguments = DrawArguments {
            vertices,
            instances,
            first_vertex,
            first_instance,
        };
        list.dispatched = true;
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_draw_list_create(
    device: usize,
    cookie: u64,
    storage: usize,
    allocator: usize,
    allocator_cookie: u64,
    output: *mut u64,
) -> i32 {
    unsafe {
        create_list(
            device,
            cookie,
            storage,
            allocator,
            allocator_cookie,
            Kind::Direct,
            DirectMode::Draw,
            false,
            output,
        )
    }
}

/// One explicit closed RT/COPY_DEST/RT transaction writes the initialized image
/// from a real native UPLOAD source. No hidden persistent state is introduced.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_image_upload_list_create(
    device: usize,
    cookie: u64,
    storage: usize,
    allocator: usize,
    allocator_cookie: u64,
    output: *mut u64,
) -> i32 {
    unsafe {
        create_list(
            device,
            cookie,
            storage,
            allocator,
            allocator_cookie,
            Kind::Direct,
            DirectMode::ImageUpload,
            false,
            output,
        )
    }
}

/// A genuine COPY-created image already has the required logical transfer
/// state. Retain its generation without manufacturing an application barrier.
// The common policy lock protects accepted state and the retained generation.
// Specific command-local points override an earlier whole-resource baseline.
fn image_state_at(list:&List,image:&ImageLease,resource:usize,cookie:u64,subresource:u32)->u32{
    recorded_image_state(list.sampled_states.tail,resource,cookie,subresource)
        .unwrap_or_else(||unsafe{image.logical_subresource_state_locked(subresource)})
}
// The first use in a public list may follow an unsubmitted predecessor.
// Local states remain authoritative; execution ordering belongs to the runtime.
fn image_use_state_at(list:&List,image:&ImageLease,resource:usize,cookie:u64,subresource:u32,required:u32)->u32{
    recorded_image_state(list.sampled_states.tail,resource,cookie,subresource)
        .unwrap_or_else(||if list.runtime_error!=0{required}else{unsafe{image.logical_subresource_state_locked(subresource)}})
}
fn image_uniform_state(list:&List,image:&ImageLease,resource:usize,cookie:u64)->Option<u32>{
    let first=image_state_at(list,image,resource,cookie,0);
    (1..image.subresource_count()).all(|sub|image_state_at(list,image,resource,cookie,sub)==first).then_some(first)
}
fn record_texture_transfer(
    storage: usize,
    cookie: u64,
    resource: usize,
    resource_cookie: u64,
    buffer: usize,
    buffer_cookie: u64,
    footprint: ImageReadbackFootprint,
    upload: bool,
    mode: u32,
) -> i32 {
    let region=mode!=0;let tile=mode>=2;let samples=if tile{1u32<<(mode-2).min(4)}else{1};
    if mode>6{return INVALID;}
    let mut footprint=footprint;
    let bytes = match if tile {
        footprint.tile_byte_extent(samples)
    } else if region {
        footprint.region_byte_extent()
    } else {
        footprint.byte_extent()
    } {
        Some(v) => v,
        None => return INVALID,
    };
    let acquired = with_registry(|r| {
        let index = r.list(storage, cookie).ok_or(INVALID)?;
        let list = &mut r.lists[index];
        if list.operating {
            return Err(BUSY);
        }
        if !public_work_stream(list)
            || list.phase != Phase::Recording
        {
            return Err(INVALID);
        }
        list.operating = true;
        Ok((
            index,
            list.device,
            list.device_cookie,
            buffer_use_state_for(
                list,
                buffer,
                buffer_cookie,
                if upload {
                    native_resources::COPY_SOURCE
                } else {
                    native_resources::COPY_DEST
                },
            ),
        ))
    });
    let (index, device, device_cookie, buffer_state) = match acquired {
        Ok(v) => v,
        Err(e) => return e,
    };
    let image = match native_images::retain_recorded_image(
        device,
        device_cookie,
        resource,
        resource_cookie,
    ) {
        Ok(v) => v,
        Err(e) => {
            binding_failed(index);
            return e;
        }
    };
    let copy_state = if upload {
        native_resources::COPY_DEST
    } else {
        native_resources::COPY_SOURCE
    };
    let state = native_objects::with_device_admission(device, device_cookie, || {
        let list = unsafe { &(*REGISTRY.0.get()).lists[index] };
        if image.sample_count() != samples
            || !image.footprint_format(footprint.source_subresource,footprint.format)
            || (image.is_depth() && !tile &&
                (footprint.destination_x!=0 || footprint.destination_y!=0 || footprint.destination_z!=0))
            || !image
                .subresource_extent(footprint.source_subresource)
                .is_some_and(|extent| {
                    if region && (!image.is_depth() || tile) {
                        let (bw,bh,_)=native_images::formats::copy_geometry(footprint.format).unwrap();
                        if (footprint.width%bw!=0 && footprint.destination_x.checked_add(footprint.width)!=Some(extent.0))
                            || (footprint.height%bh!=0 && footprint.destination_y.checked_add(footprint.height)!=Some(extent.1)){return false;}
                        footprint
                            .destination_x
                            .checked_add(footprint.width)
                            .is_some_and(|end| end <= extent.0)
                            && footprint
                                .destination_y
                                .checked_add(footprint.height)
                                .is_some_and(|end| end <= extent.1)
                            && footprint
                                .destination_z
                                .checked_add(footprint.depth)
                                .is_some_and(|end| end <= extent.2)
                    } else {
                        extent == (footprint.width, footprint.height, footprint.depth)
                    }
                })
            || !image.supports_state(copy_state)
        {
            return Err(INVALID);
        }
        let current = image_use_state_at(
            list,
            &image,
            resource,
            resource_cookie,
            footprint.source_subresource as u32,
            copy_state,
        );
        if current != 0 && current & copy_state != copy_state {
            return Err(INVALID);
        }
        Ok(if current == 0 && upload { copy_state } else { current })
    });
    let final_state = match state {
        Ok(v) => v,
        Err(e) => {
            native_images::release_initialized_image(image);
            binding_failed(index);
            return e;
        }
    };
    let mut command = GraphicsRecording {
        next: 0,active_query_next:0,
        pipeline: None,
        root: None,
        target: None,
        extra_targets: [const { None }; 7],
        depth: None,
        index: None,
        work: GraphicsWork {
            kind: TEXTURE_TRANSFER,
            ..GraphicsWork::default()
        },
        query: None,
        destination_write: None,
        image_clear: None,
        copy: None,
        texture_upload: None,
        image_state:0,copy_source_image: None,predicate_source:None,
        indirect: None,
        stream_output: [const { None }; 4],
        vertices: VertexBindings::new(),
        cbvs: CbvBindings::new(),
    };
    let token = if upload {
        match native_resources::retain_texture_source(
            device,
            device_cookie,
            buffer,
            buffer_cookie,
            footprint.offset,
            bytes,
            buffer_state,
        ) {
            Ok(v) => {
                let token = v.token();
                footprint.offset=v.offset;
                command.texture_upload = Some(v);
                Ok(token)
            }
            Err(e) => Err(e),
        }
    } else {
        match native_resources::retain_texture_destination(
            device,
            device_cookie,
            buffer,
            buffer_cookie,
            footprint.offset,
            bytes,
            buffer_state,
        ) {
            Ok(v) => {
                let token = v.token;
                footprint.offset=v.offset;
                command.destination_write = Some(v);
                Ok(token)
            }
            Err(e) => Err(e),
        }
    };
    let buffer_token = match token {
        Ok(v) => v,
        Err(e) => {
            native_images::release_initialized_image(image);
            binding_failed(index);
            return e;
        }
    };
    command.work.texture = TextureTransferWork {
        image: image.token(),
        buffer: buffer_token,
        upload: upload as u32,
        region: mode,
        footprint,
    };
    let state = SampledStateRecording {
        next: 0,
        previous: 0,
        image,
        resource,
        cookie: resource_cookie,
        current: final_state,
        subresource: footprint.source_subresource as u32,
    };
    let point =
        unsafe { ql_dx12_native_recording_allocate(core::mem::size_of::<SampledStateRecording>()) }
            as *mut SampledStateRecording;
    let memory =
        unsafe { ql_dx12_native_recording_allocate(core::mem::size_of::<GraphicsRecording>()) }
            as *mut GraphicsRecording;
    if point.is_null() || memory.is_null() {
        if !point.is_null() {
            unsafe {
                ql_dx12_native_recording_free(point.cast());
            }
        }
        if !memory.is_null() {
            unsafe {
                ql_dx12_native_recording_free(memory.cast());
            }
        }
        native_images::release_initialized_image(state.image);
        release_graphics_recording(command);
        binding_failed(index);
        return NO_MEMORY;
    }
    command.image_state=point as usize;
    unsafe {
        point.write(state);
        memory.write(command);
    }
    let result = native_objects::with_device_admission(device, device_cookie, || {
        let list = unsafe { &mut (*REGISTRY.0.get()).lists[index] };
        assert!(list.operating && list.phase == Phase::Recording);
        unsafe {
            (*point).previous = list.sampled_states.tail;
            if list.sampled_states.tail != 0 {
                (*(list.sampled_states.tail as *mut SampledStateRecording)).next = point as usize;
            } else {
                list.sampled_states.head = point as usize;
            }
        }
        list.sampled_states.tail = point as usize;
        list.graphics_stream.append(memory as usize);
        list.dispatched = true;
        list.operating = false;
        Ok(())
    });
    match result {
        Ok(()) => 0,
        Err(e) => {
            native_images::release_initialized_image(unsafe { point.read() }.image);
            release_graphics_recording(unsafe { memory.read() });
            unsafe {
                ql_dx12_native_recording_free(point.cast());
                ql_dx12_native_recording_free(memory.cast());
            }
            binding_failed(index);
            e
        }
    }
}

fn prepare_initial_image_transfer(storage:usize,cookie:u64,resource:usize,resource_cookie:u64,subresource:u64,copy_state:u32)->Result<(),i32>{
    let owned=with_registry(|registry|{
        let index=registry.list(storage,cookie).ok_or(INVALID)?;let list=&mut registry.lists[index];
        if list.operating{return Err(BUSY);}
        if list.runtime_error==0 || list.image_transition.is_some() || !image_recording_base(list){return Ok(None);}
        if !matches!(list.kind,Kind::Direct|Kind::Copy) || list.phase!=Phase::Recording || list.dispatched || list.copy.is_some() || list.graphics_stream.count!=0{return Err(INVALID);}
        list.operating=true;Ok(Some((index,list.device,list.device_cookie)))
    })?;
    let Some((index,device,device_cookie))=owned else{return Ok(());};
    let mut image=match native_images::retain_recorded_image(device,device_cookie,resource,resource_cookie){Ok(v)=>Some(v),Err(e)=>{binding_failed(index);return Err(e);}};
    let result=native_objects::with_device_admission(device,device_cookie,||{
        let candidate=image.as_ref().unwrap();
        let list=unsafe{&mut (*REGISTRY.0.get()).lists[index]};
        if subresource>=u64::from(candidate.subresource_count()){return Err(INVALID);}
        let current=image_state_at(list,candidate,resource,resource_cookie,subresource as u32);
        if current!=copy_state && (current!=0 || candidate.is_depth()){return Err(INVALID);}
        let layer=subresource as u32;
        list.image_transition=Some(ImageTransitionRecording{copy_state,boundary_state:current,final_state:if current==0 && copy_state==native_resources::COPY_SOURCE{0}else{copy_state},image:image.take().unwrap(),resource,cookie:resource_cookie,layer,closed:false,readback:None,upload:None});
        list.direct_mode=if copy_state==native_resources::COPY_DEST{DirectMode::ImageUpload}else{DirectMode::ImageTransition};list.operating=false;Ok(())
    });
    if let Some(image)=image{native_images::release_initialized_image(image);}
    if result.is_err(){binding_failed(index);}result
}

/// C snapshots the active genuine placed source layout. The non-Copy upload
/// read lease blocks Map/retire and survives all attempted submissions/reset.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_image_upload_record(
    storage: usize,
    cookie: u64,
    source: usize,
    source_cookie: u64,
    destination: usize,
    destination_cookie: u64,
    footprint: *const ImageUploadFootprint,
) -> i32 {
    if footprint.is_null() {
        return INVALID;
    }
    let footprint = unsafe { footprint.read() };
    let bytes = match footprint.byte_extent() {
        Some(bytes) => bytes,
        None => return INVALID,
    };
    if with_registry(|r|r.list(storage,cookie).is_some_and(|i|public_work_stream(&r.lists[i]))){
        let f=ImageReadbackFootprint{offset:footprint.offset,source_subresource:footprint.destination_subresource,row_pitch:footprint.row_pitch,slice_pitch:footprint.slice_pitch,width:footprint.width,height:footprint.height,depth:footprint.depth,format:footprint.format,destination_x:footprint.destination_x,destination_y:footprint.destination_y,destination_z:footprint.destination_z,reserved:footprint.reserved};
        return record_texture_transfer(storage,cookie,destination,destination_cookie,source,source_cookie,f,true,0);
    }
    if let Err(status)=prepare_initial_image_transfer(storage,cookie,destination,destination_cookie,footprint.destination_subresource,native_resources::COPY_DEST){return status;}
    let owned = with_registry(|registry| {
        let index = registry.list(storage, cookie).ok_or(INVALID)?;
        let list = &mut registry.lists[index];
        if list.operating {
            return Err(BUSY);
        }
        if !matches!(list.kind,Kind::Direct|Kind::Copy)
            || list.direct_mode != DirectMode::ImageUpload
            || list.phase != Phase::Recording
        {
            return Err(INVALID);
        }
        let transition = list.image_transition.as_ref().ok_or(INVALID)?;
        if transition.closed
            || transition.upload.is_some()
            || transition.resource != destination
            || transition.cookie != destination_cookie
            || !transition.covers_layer(footprint.destination_subresource)
            || transition.image.sample_count() != 1
            || !native_images::footprint_format(transition.image.format(),footprint.format)
            || transition.image.subresource_extent(footprint.destination_subresource) != Some((footprint.width,footprint.height,footprint.depth))
        {
            return Err(INVALID);
        }
        list.operating = true;
        Ok((
            index,
            list.device,
            list.device_cookie,
            transition.image.adapter(),
        ))
    });
    let (index, device, device_cookie, adapter) = match owned {
        Ok(owned) => owned,
        Err(status) => return status,
    };
    let buffer = match native_resources::retain_upload(
        device,
        device_cookie,
        source,
        source_cookie,
        footprint.offset,
        bytes,
    ) {
        Ok(buffer) => buffer,
        Err(status) => {
            binding_failed(index);
            return status;
        }
    };
    let status = if buffer.adapter() == adapter {
        unsafe { ql_dx12_native_parent_status(adapter) }
    } else {
        INVALID
    };
    if status < 0 {
        native_resources::release_upload(buffer);
        binding_failed(index);
        return status;
    }
    let mut candidate = Some(buffer);
    let committed = native_objects::with_device_admission(device, device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let list = &mut registry.lists[index];
        list.image_transition
            .as_mut()
            .expect("pinned exact open image transition")
            .upload = Some(ImageUploadRecording {
            buffer: candidate.take().expect("unique exact upload source owner"),
            footprint,
        });
        list.operating = false;
        Ok(())
    });
    match committed {
        Ok(()) => 0,
        Err(status) => {
            native_resources::release_upload(
                candidate.expect("failed publication retains upload source"),
            );
            binding_failed(index);
            status
        }
    }
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueKind {
    Direct = 0,
    Compute = 1,
    Copy = 2,
}

#[derive(Clone, Copy)]
pub struct FenceQueueIdentity {
    pub storage: usize,
    pub cookie: u64,
    pub device: usize,
    pub device_cookie: u64,
    pub adapter: usize,
    pub kind: QueueKind,
    pub wddm_owner: usize,
}
fn fence_identity(queue: &Queue) -> FenceQueueIdentity {
    let kind = match queue.kind {
        Kind::Direct => QueueKind::Direct,
        Kind::Compute => QueueKind::Compute,
        Kind::Copy => QueueKind::Copy,
    };
    FenceQueueIdentity {
        storage: queue.storage,
        cookie: queue.cookie,
        device: queue.device,
        device_cookie: queue.device_cookie,
        adapter: queue.adapter,
        kind,
        wddm_owner: queue.wddm_owner,
    }
}
/// Reserve the real DIRECT queue while the selected Vulkan device presents
/// one frame. A separate per-target pin prevents premature queue retirement.
pub fn begin_present_operation(
    storage: usize,
    cookie: u64,
    device: usize,
    device_cookie: u64,
) -> Result<(FenceQueueIdentity, bool), i32> {
    with_registry(|registry| {
        let index = registry.queue(storage, cookie).ok_or(INVALID)?;
        if registry.mapping_queue.is_some_and(|(adapter,_)|adapter==registry.queues[index].adapter){return Err(BUSY);}
        let queue = &mut registry.queues[index];

        if queue.kind != Kind::Direct
            || queue.device != device
            || queue.device_cookie != device_cookie
        {
            return Err(INVALID);
        }
        if queue.fault < 0 {
            return Err(queue.fault);
        }
        if queue.operating || queue.pending.is_some() {
            return Err(BUSY);
        }
        queue.operating = true;
        Ok((fence_identity(queue), queue.managed_fences))
    })
}

pub fn end_queue_operation(storage: usize, cookie: u64, fault: i32) {
    with_registry(|registry| {
        let index = registry
            .queue(storage, cookie)
            .expect("active operation owns queue");
        let queue = &mut registry.queues[index];
        assert!(queue.operating);
        if fault < 0 && queue.fault >= 0 {
            queue.fault = fault;
        }
        queue.operating = false;
    });
}

pub fn retain_presentation_queue(identity: FenceQueueIdentity) {
    with_registry(|registry| {
        let index = registry
            .queue(identity.storage, identity.cookie)
            .expect("present operation pins queue");
        let queue = &mut registry.queues[index];
        assert!(queue.operating);
        // The adapter's fixed presentation capacity bounds this count.
        queue.presentation_references += 1;
    });
}

pub fn release_presentation_queue(identity: FenceQueueIdentity) {
    with_registry(|registry| {
        let index = registry
            .queue(identity.storage, identity.cookie)
            .expect("presentation owns queue reference");
        let queue = &mut registry.queues[index];
        assert!(queue.presentation_references > 0);
        queue.presentation_references -= 1;
    });
}

pub fn queue_managed(storage:usize,cookie:u64)->bool{
    with_registry(|r|r.queue(storage,cookie).is_some_and(|i|r.queues[i].managed_fences))
}
/// Runtime queues join the existing scheduler on first work or fence use.
/// The backend operation gate serializes concurrent first users outside policy
/// locks;creation itself needs no worker or rollback after OS context creation.
pub fn ensure_public_queue_managed(storage:usize,cookie:u64)->i32 {
    let public=with_registry(|registry|{
        let index=registry.queue(storage,cookie).ok_or(INVALID)?;let q=&registry.queues[index];
        if q.runtime_detached{return Err(INVALID);}Ok(q.public_queue)
    });
    match public{Err(status)=>return status,Ok(false)=>return 0,Ok(true)=>()}
    if queue_managed(storage,cookie){return 0;}
    unsafe extern "C"{fn ql_dx12_backend_operation_enter(wait:u32)->i32;fn ql_dx12_backend_operation_leave();fn ql_dx12_fence_queue_attach(storage:usize,cookie:u64)->i32;}
    let status=unsafe{ql_dx12_backend_operation_enter(1)};if status<0{return status;}
    let status=if queue_managed(storage,cookie){0}else{unsafe{ql_dx12_fence_queue_attach(storage,cookie)}};
    unsafe{ql_dx12_backend_operation_leave()};status
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_runtime_execute_many(storage:usize,cookie:u64,count:usize,refs:*const ListReference)->i32 {
    if count>CAPACITY || (count!=0 && refs.is_null()){return INVALID;}
    if count!=0{let status=ensure_public_queue_managed(storage,cookie);if status<0{return status;}}
    unsafe{ql_dx12_native_execute_many(storage,cookie,count,refs)}
}
pub fn begin_fence_attach(storage: usize, cookie: u64) -> Result<FenceQueueIdentity, i32> {
    with_registry(|registry| {
        let index = registry.queue(storage, cookie).ok_or(INVALID)?;
        let queue = &mut registry.queues[index];
        if queue.operating || queue.managed_fences {
            return Err(BUSY);
        }
        if queue.fault < 0 {
            return Err(queue.fault);
        }
        queue.operating = true;
        Ok(fence_identity(queue))
    })
}
pub fn finish_fence_attach(storage: usize, cookie: u64, success: bool) {
    with_registry(|registry| {
        let index = registry
            .queue(storage, cookie)
            .expect("attach pins native queue");
        let queue = &mut registry.queues[index];
        assert!(queue.operating && !queue.managed_fences);
        queue.managed_fences = success;
        queue.operating = false;
    });
}
pub struct ScheduledListLease {
    queue: usize,
    queue_cookie: u64,
    list: usize,
    list_cookie: u64,
    generation: u64,
    batch: usize,
}
struct ScheduledBatch {
    count: usize,
    refs: [ListReference; CAPACITY],
    leases: [Option<ScheduledListLease>; CAPACITY],
}
pub fn reserve_scheduled_many(
    queue: FenceQueueIdentity,
    refs: &[ListReference],
) -> Result<ScheduledListLease, i32> {
    if refs.is_empty() || refs.len() > CAPACITY {
        return Err(INVALID);
    }
    let memory =
        unsafe { ql_dx12_native_recording_allocate(core::mem::size_of::<ScheduledBatch>()) }
            as *mut ScheduledBatch;
    if memory.is_null() {
        return Err(NO_MEMORY);
    }
    unsafe {
        memory.write(ScheduledBatch {
            count: refs.len(),
            refs: [ListReference {
                storage: 0,
                cookie: 0,
            }; CAPACITY],
            leases: [const { None }; CAPACITY],
        });
    }
    let batch = unsafe { &mut *memory };
    for (i, reference) in refs.iter().enumerate() {
        batch.refs[i] = *reference;
        match reserve_scheduled_list(queue, reference.storage, reference.cookie) {
            Ok(lease) => batch.leases[i] = Some(lease),
            Err(e) => {
                for lease in batch.leases.iter_mut().filter_map(Option::take) {
                    release_scheduled_list(lease);
                }
                unsafe {
                    ql_dx12_native_recording_free(memory.cast());
                }
                return Err(e);
            }
        }
    }
    // Atomically validate cross-list subresource state and split-barrier handoffs before committing.
    let handoff = with_registry(|registry| {
        let mut ledgers: [Option<&crate::native_command_streams::SubresourceStateLedger>; CAPACITY] =
            [None; CAPACITY];
        for (slot, reference) in refs.iter().enumerate() {
            let idx = registry
                .list(reference.storage, reference.cookie)
                .ok_or(INVALID)?;
            ledgers[slot] = split_ledger_ref(&registry.lists[idx]);
        }
        crate::native_command_streams::validate_batch_handoff(&ledgers[..refs.len()])
    });
    if let Err(e) = handoff {
        for lease in batch.leases.iter_mut().filter_map(Option::take) {
            release_scheduled_list(lease);
        }
        unsafe {
            ql_dx12_native_recording_free(memory.cast());
        }
        return Err(e);
    }
    let mut first = batch.leases[0].take().unwrap();
    first.batch = memory as usize;
    Ok(first)
}
pub fn reserve_scheduled_list(
    queue: FenceQueueIdentity,
    list: usize,
    list_cookie: u64,
) -> Result<ScheduledListLease, i32> {
    with_registry(|registry| {
        let qi = registry.queue(queue.storage, queue.cookie).ok_or(INVALID)?;
        let li = registry.list(list, list_cookie).ok_or(INVALID)?;
        let q = &registry.queues[qi];
        let slot = &registry.lists[li];
        if !q.managed_fences
            || q.device != slot.device
            || q.device_cookie != slot.device_cookie
            || q.kind != slot.kind
            || !executable(slot)
        {
            return Err(INVALID);
        }
        if slot.operating || slot.scheduled_owner != 0 {
            return Err(BUSY);
        }
        if q.fault < 0 {
            return Err(q.fault);
        }
        let generation = registry.lists[li].generation;
        registry.lists[li].operating = true;
        registry.lists[li].scheduled_owner = queue.cookie;
        Ok(ScheduledListLease {
            queue: queue.storage,
            queue_cookie: queue.cookie,
            list,
            list_cookie,
            generation,
            batch: 0,
        })
    })
}
/// Inspect only resources consumed by this published generation. Logical
/// leases resolve current backing; used table slots remain mutable until real
/// hydration and are observed without taking a descriptor-generation reference.
#[allow(dead_code)]
pub(crate) unsafe fn scheduled_list_names_allocation_locked(lease:&ScheduledListLease,allocation:u32)->bool{
    let r=unsafe{&*REGISTRY.0.get()};
    let index=r.list(lease.list,lease.list_cookie).expect("published list owner");
    let list=&r.lists[index];
    assert!(list.generation==lease.generation && list.scheduled_owner==lease.queue_cookie && list.operating && executable(list));
    let cbvs=|bindings:&CbvBindings|{
        let mut next=bindings.head;
        for _ in 0..bindings.count{let node=unsafe{&*(next as *const CbvBindingNode)};next=node.next;
            if node.range.as_ref().is_some_and(|v|unsafe{v.names_allocation_locked(allocation)}){return true;}
            if let Some(key)=node.table.as_ref() && unsafe{
                key.heap.slot_names_allocation_locked(key.handle,key.offset,allocation,matches!(node.work.kind,20|22|23))
            }{return true;}
        }false
    };
    let vertices=|bindings:&VertexBindings|{
        let mut next=bindings.head;
        for _ in 0..bindings.count{let node=unsafe{&*(next as *const VertexBindingNode)};next=node.next;
            if node.range.as_ref().is_some_and(|v|unsafe{v.names_allocation_locked(allocation)}){return true;}
        }false
    };
    let mut next=list.graphics_stream.head;
    for _ in 0..list.graphics_stream.count{
        let node=unsafe{&*(next as *const GraphicsRecording)};next=node.next;
        if node.copy.as_ref().is_some_and(|v|unsafe{v.names_allocation_locked(allocation)}) ||
            node.target.iter().chain(node.extra_targets.iter().flatten()).chain(node.depth.iter()).any(|v|unsafe{v.names_allocation_locked(allocation)}) ||
            node.index.as_ref().is_some_and(|v|unsafe{v.range.names_allocation_locked(allocation)}) ||
            node.destination_write.as_ref().is_some_and(|v|unsafe{v.names_allocation_locked(allocation)}) ||
            node.texture_upload.as_ref().is_some_and(|v|unsafe{v.names_allocation_locked(allocation)}) ||
            node.copy_source_image.as_ref().is_some_and(|v|unsafe{v.names_allocation_locked(allocation)}) ||
            node.predicate_source.as_ref().is_some_and(|v|unsafe{v.names_allocation_locked(allocation)}) ||
            node.indirect.as_ref().is_some_and(|v|unsafe{v.arguments.names_allocation_locked(allocation)}) ||
            node.image_clear.as_ref().is_some_and(|v|unsafe{v.image().names_allocation_locked(allocation)}) ||
            node.stream_output.iter().flatten().any(|v|unsafe{v.data.names_allocation_locked(allocation)||v.counter.names_allocation_locked(allocation)}) ||
            vertices(&node.vertices) || cbvs(&node.cbvs){return true;}
        if node.image_state!=0{
            let state=unsafe{&*(node.image_state as *const SampledStateRecording)};
            if unsafe{state.image.names_allocation_locked(allocation)}{return true;}
        }
    }
    if list.graphics_stream.count==0 {
        if list.copy.iter().chain(list.extra_copies.iter().flatten()).any(|v|unsafe{v.names_allocation_locked(allocation)}) ||
            list.index_binding.as_ref().is_some_and(|v|unsafe{v.range.names_allocation_locked(allocation)}) || vertices(&list.vertex_bindings) || cbvs(&list.cbv_bindings) ||
            list.render_target.iter().chain(list.extra_render_targets.iter().flatten()).chain(list.depth_target.iter()).any(|v|unsafe{v.names_allocation_locked(allocation)}) ||
            list.clear.as_ref().is_some_and(|v|unsafe{v.target.names_allocation_locked(allocation)}) ||
            list.resolve.as_ref().is_some_and(|v|unsafe{v.source.names_allocation_locked(allocation)||v.destination.names_allocation_locked(allocation)}){return true;}
        if list.image_transition.iter().chain(list.image_copy_peer.iter()).any(|v|unsafe{
            v.image.names_allocation_locked(allocation) || v.readback.as_ref().is_some_and(|b|b.buffer.names_allocation_locked(allocation)) ||
                v.upload.as_ref().is_some_and(|b|b.buffer.names_allocation_locked(allocation))
        }){return true;}
    }
    if lease.batch!=0{
        let batch=unsafe{&*(lease.batch as *const ScheduledBatch)};
        if batch.leases.iter().flatten().any(|other|unsafe{scheduled_list_names_allocation_locked(other,allocation)}){return true;}
    }
    false
}
pub fn release_scheduled_list(lease: ScheduledListLease) {
    if lease.batch != 0 {
        let mut batch = unsafe { (lease.batch as *const ScheduledBatch).read() };
        unsafe {
            ql_dx12_native_recording_free(lease.batch as *mut core::ffi::c_void);
        }
        for other in batch.leases.iter_mut().filter_map(Option::take) {
            release_scheduled_list(other);
        }
    }
    with_registry(|registry| {
        if let Some(index) = registry.list(lease.list, lease.list_cookie) {
            let list = &mut registry.lists[index];
            if list.scheduled_owner == lease.queue_cookie && list.generation == lease.generation {
                list.scheduled_owner = 0;
                list.operating = false;
            }
        }
    });
}
#[derive(Clone, Copy)]
pub struct ScheduledListKey {
    batch: usize,
    queue: usize,
    queue_cookie: u64,
    list: usize,
    list_cookie: u64,
    generation: u64,
}
pub fn scheduled_list_key(lease: &ScheduledListLease) -> ScheduledListKey {
    ScheduledListKey {
        batch: lease.batch,
        queue: lease.queue,
        queue_cookie: lease.queue_cookie,
        list: lease.list,
        list_cookie: lease.list_cookie,
        generation: lease.generation,
    }
}
/// The scheduling owner retains the unique lease while this copied key is used.
pub fn execute_scheduled(key: ScheduledListKey) -> i32 {
    let status = execute_immediate(
        key.queue,
        key.queue_cookie,
        key.list,
        key.list_cookie,
        Some(key.generation),
        if key.batch == 0 {
            None
        } else {
            let batch = unsafe { &*(key.batch as *const ScheduledBatch) };
            Some(&batch.refs[..batch.count])
        },
    );
    // Only a still-owned pre-submit reservation makes BUSY retryable. Any
    // uncertain or attempted failure poisons the logical queue. A public
    // pre-submit refusal remains retryable after its unsent tail is canceled.
    let status = if status == BUSY && !scheduled_list_reserved(key) {
        FAIL
    } else {
        status
    };
    if status < 0 && status != BUSY {
        with_registry(|registry| {
            if let Some(index) = registry.queue(key.queue, key.queue_cookie) {
                let queue = &mut registry.queues[index];
                if !queue.public_queue || queue.pending.is_some() || queue.fault<0 {
                  if queue.fault >= 0 || queue.fault == BUSY {
                    queue.fault = status;
                  }
                }
            }
        });
    }
    status
}
pub fn public_queue_pre_attempt_error(identity:FenceQueueIdentity)->bool {
    with_registry(|r|r.queue(identity.storage,identity.cookie).is_some_and(|i|{
        let q=&r.queues[i];q.public_queue && q.pending.is_none() && q.fault>=0
    }))
}

/// A busy return is retryable only while the exact pre-submit reservation
/// remains held. Accepted or uncertain work must never be submitted again.
pub fn scheduled_list_reserved(key: ScheduledListKey) -> bool {
    with_registry(|registry| {
        registry
            .list(key.list, key.list_cookie)
            .is_some_and(|index| {
                let list = &registry.lists[index];
                list.generation == key.generation
                    && executable(list)
                    && list.operating
                    && list.scheduled_owner == key.queue_cookie
            })
    })
}
/// Every logical queue shares the selected VkQueue. The scheduler waits for the
/// accepted owner before starting another command; blocked CPU waits consume no
/// VkQueue slot and unrelated logical queues remain eligible.
/// Exclude every submission/present on this adapter until OS paging finishes.
pub fn begin_mapping_operation(identity:FenceQueueIdentity)->Result<(),i32>{
    with_registry(|r|{
        if let Some(owner)=r.mapping_queue {
            return if owner==(identity.adapter,identity.cookie){Ok(())}else{Err(BUSY)};
        }
        let index=r.queue(identity.storage,identity.cookie).ok_or(INVALID)?;
        let q=&r.queues[index];
        if q.device!=identity.device || q.device_cookie!=identity.device_cookie{return Err(INVALID);}
        if q.fault<0{return Err(q.fault);}
        if r.queues.iter().any(|q|q.state!=State::Vacant && q.adapter==identity.adapter && (q.operating || q.pending.is_some())){return Err(BUSY);}
        r.mapping_queue=Some((identity.adapter,identity.cookie));Ok(())
    })
}
/// Sparse binding uses the retained Windows queue's real submission scope.
pub fn begin_mapping_submission(identity:FenceQueueIdentity)->Result<usize,i32>{
    let owner=with_registry(|r|{let i=r.queue(identity.storage,identity.cookie).ok_or(INVALID)?;
        if r.mapping_queue!=Some((identity.adapter,identity.cookie)){return Err(BUSY);}
        Ok(r.queues[i].wddm_owner)})?;
    let status=unsafe{ql_dx12_wddm_submission_begin_history(owner,0,core::ptr::null())};
    if status<0{Err(status)}else{Ok(owner)}
}
pub fn end_mapping_submission(owner:usize){unsafe{ql_dx12_wddm_submission_end(owner)}}
pub fn end_mapping_operation(cookie:u64){
    with_registry(|r|{if r.mapping_queue.is_some_and(|(_,owner)|owner==cookie){r.mapping_queue=None;}});
}

pub fn fence_adapter_idle(adapter: usize) -> bool {
    with_registry(|registry| {
        !registry.queues.iter().any(|queue| {
            queue.state != State::Vacant
                && queue.adapter == adapter
                && (queue.operating || queue.pending.is_some())
        })
    })
}
pub fn fence_queue_status(storage: usize, cookie: u64) -> Result<(), i32> {
    with_registry(|registry| {
        let index = registry.queue(storage, cookie).ok_or(INVALID)?;
        let queue = &registry.queues[index];
        if queue.fault < 0 {
            Err(queue.fault)
        } else if queue.operating || queue.pending.is_some() {
            Err(BUSY)
        } else {
            Ok(())
        }
    })
}

/// Private net-state resolve. Both resources enter and leave in RENDER_TARGET.
/// This consumes one entire source array layer and its matching destination.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_color_resolve_record(
    storage: usize,
    cookie: u64,
    source: usize,
    source_cookie: u64,
    destination: usize,
    destination_cookie: u64,
    source_layer: u32,
    destination_layer: u32,
) -> i32 {
    color_resolve_record(
        storage,
        cookie,
        source,
        source_cookie,
        destination,
        destination_cookie,
        source_layer,
        destination_layer,
        None,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_color_resolve_record_typed(
    storage: usize,
    cookie: u64,
    source: usize,
    source_cookie: u64,
    destination: usize,
    destination_cookie: u64,
    source_layer: u32,
    destination_layer: u32,
    format: u32,
) -> i32 {
    if format == 0 {
        return INVALID;
    }
    color_resolve_record(
        storage,
        cookie,
        source,
        source_cookie,
        destination,
        destination_cookie,
        source_layer,
        destination_layer,
        Some(format),
    )
}

fn record_shared_resolve(storage:usize,cookie:u64,source:usize,source_cookie:u64,destination:usize,destination_cookie:u64,source_subresource:u32,destination_subresource:u32,format:Option<u32>)->i32{
    if source==destination{return INVALID;}
    let acquired=with_registry(|r|{let index=r.list(storage,cookie).ok_or(INVALID)?;let list=&mut r.lists[index];if list.operating{return Err(BUSY);}if list.kind!=Kind::Direct||!public_work_stream(list)||list.phase!=Phase::Recording{return Err(INVALID);}list.operating=true;Ok((index,list.device,list.device_cookie))});
    let (index,device,device_cookie)=match acquired{Ok(v)=>v,Err(e)=>return e};
    let src=match native_images::retain_recorded_image(device,device_cookie,source,source_cookie){Ok(v)=>v,Err(e)=>{binding_failed(index);return e;}};
    let dst=match native_images::retain_recorded_image(device,device_cookie,destination,destination_cookie){Ok(v)=>v,Err(e)=>{native_images::release_initialized_image(src);binding_failed(index);return e;}};
    let compatible=!src.is_depth()&&!dst.is_depth()&&native_images::resolve_formats_compatible(src.format(),dst.format(),format)&&src.sample_count()>1&&dst.sample_count()==1&&src.resource_type()==native_images::IMAGE_RESOURCE_TEXTURE2D&&dst.resource_type()==native_images::IMAGE_RESOURCE_TEXTURE2D&&src.subresource_extent(u64::from(source_subresource)).is_some()&&src.subresource_extent(u64::from(source_subresource))==dst.subresource_extent(u64::from(destination_subresource));
    let states=if compatible{native_objects::with_device_admission(device,device_cookie,||{let list=unsafe{&(*REGISTRY.0.get()).lists[index]};if image_use_state_at(list,&src,source,source_cookie,source_subresource,RESOLVE_SOURCE)!=RESOLVE_SOURCE||image_use_state_at(list,&dst,destination,destination_cookie,destination_subresource,RESOLVE_DEST)!=RESOLVE_DEST{return Err(INVALID);}Ok(())})}else{Err(INVALID)};
    if let Err(e)=states{native_images::release_initialized_image(src);native_images::release_initialized_image(dst);binding_failed(index);return e;}
    let work=GraphicsWork{kind:IMAGE_RESOLVE,image_resolve:ImageResolveWork{source:src.token(),destination:dst.token(),source_subresource,destination_subresource},..GraphicsWork::default()};
    append_image_pair_work(index,device,device_cookie,src,dst,(destination,destination_cookie),destination_subresource,RESOLVE_DEST,work)
}

fn color_resolve_record(
    storage: usize,
    cookie: u64,
    source: usize,
    source_cookie: u64,
    destination: usize,
    destination_cookie: u64,
    source_layer: u32,
    destination_layer: u32,
    format: Option<u32>,
) -> i32 {
    if with_registry(|r|r.list(storage,cookie).is_some_and(|i|public_work_stream(&r.lists[i]))){
        return record_shared_resolve(storage,cookie,source,source_cookie,destination,destination_cookie,source_layer,destination_layer,format);
    }
    let owned = with_registry(|registry| {
        let index = registry.list(storage, cookie).ok_or(INVALID)?;
        let list = &mut registry.lists[index];
        if list.operating {
            return Err(BUSY);
        }
        if list.kind != Kind::Direct
            || !matches!(list.direct_mode,DirectMode::Draw|DirectMode::RenderTarget)
            || list.phase != Phase::Recording
            || list.resolve.is_some()
            || list.render_target.is_some()
            || list.clear.is_some()
            || source == destination
        {
            return Err(INVALID);
        }
        list.operating = true;
        Ok((index, list.device, list.device_cookie))
    });
    let (index, device, device_cookie) = match owned {
        Ok(value) => value,
        Err(status) => return status,
    };
    let (source_identity,destination_identity)=(source,destination);
    let source =
        match native_images::retain_initialized_image(device, device_cookie, source, source_cookie)
        {
            Ok(value) => value,
            Err(status) => {
                binding_failed(index);
                return status;
            }
        };
    let destination = match native_images::retain_initialized_image(
        device,
        device_cookie,
        destination,
        destination_cookie,
    ) {
        Ok(value) => value,
        Err(status) => {
            native_images::release_initialized_image(source);
            binding_failed(index);
            return status;
        }
    };
    if source.is_depth() || destination.is_depth() || !native_images::supported_color_format(source.format())
        || source.sample_count() <= 1
        || destination.sample_count() != 1
        || source.format() != destination.format()
        || format.is_some_and(|format| format != source.format())
        || source.extent() != destination.extent()
        || source.resource_type() != native_images::IMAGE_RESOURCE_TEXTURE2D
        || destination.resource_type() != native_images::IMAGE_RESOURCE_TEXTURE2D
        || source.mip_levels()!=1 || destination.mip_levels()!=1
        || source_layer >= source.array_layers()
        || destination_layer >= destination.array_layers()
    {
        native_images::release_initialized_image(source);
        native_images::release_initialized_image(destination);
        binding_failed(index);
        return INVALID;
    }
    let mut resolve = Some(ResolveRecording {
        source,
        destination,
        source_layer,
        destination_layer,
    });
    let committed = native_objects::with_device_admission(device, device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let list=&mut registry.lists[index];
        if list.runtime_error!=0 || format.is_some(){
            let value=resolve.as_ref().unwrap();
            if image_state_at(list,&value.source,source_identity,source_cookie,source_layer)!=RESOLVE_SOURCE
                || image_state_at(list,&value.destination,destination_identity,destination_cookie,destination_layer)!=RESOLVE_DEST{return Err(INVALID);}
        }
        list.direct_mode=DirectMode::RenderTarget;
        registry.lists[index].resolve = resolve.take();
        registry.lists[index].operating = false;
        Ok(())
    });
    match committed {
        Ok(()) => 0,
        Err(status) => {
            let resolve = resolve.expect("failed admission retains resolve operands");
            native_images::release_initialized_image(resolve.source);
            native_images::release_initialized_image(resolve.destination);
            binding_failed(index);
            status
        }
    }
}

/// A bounded independent depth clear retains its typed DSV until the same
/// command-generation completion/drain boundary as a color clear.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_depth_clear(
    storage: usize,
    cookie: u64,
    address: usize,
    flags: u32,
    depth: f32,
    stencil: u32,
    rect_count: u32,
    rectangles: *const ClearRect,
) -> i32 {
    if rect_count > CLEAR_RECT_LIMIT || (rect_count != 0 && rectangles.is_null()) {
        return INVALID;
    }
    if flags == 0
        || flags & !3 != 0
        || stencil > 255
        || (flags & 1 != 0 && (!depth.is_finite() || !(0.0..=1.0).contains(&depth)))
    {
        return INVALID;
    }
    let depth_stencil_flags = if flags & 1 != 0 {
        RENDER_TARGET_DEPTH_CLEAR
    } else {
        0
    } | if flags & 2 != 0 {
        RENDER_TARGET_STENCIL_CLEAR
    } else {
        0
    };
    let mut regions = ClearRegions {
        explicit: rect_count != 0,
        count: rect_count,
        ..ClearRegions::default()
    };
    for index in 0..rect_count as usize {
        regions.rectangles[index] = unsafe { rectangles.add(index).read() };
    }
    record_render_target(
        storage,
        cookie,
        address,
        Some((
            ClearColor {
                red: if flags & 1 != 0 { depth } else { 0.0 },
                green: if flags & 2 != 0 { stencil as f32 } else { 0.0 },
                blue: 0.0,
                alpha: 0.0,
            },
            regions,
        )),
        depth_stencil_flags,
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_depth_binding_allowed(storage: usize, cookie: u64) -> u32 {
    with_registry(|registry| {
        registry.list(storage, cookie).is_some_and(|index| {
            let list = &registry.lists[index];
            list.kind == Kind::Direct
                && list.direct_mode == DirectMode::Draw
                && list.phase == Phase::Recording
                && !list.operating
                && (!list.dispatched || list.runtime_error != 0)
        })
    }) as u32
}
/// One atomic OM snapshot owns both exact descriptor generations. No partial
/// binding escapes if either operand is invalid or native fault admission fails.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_render_targets_bind(
    storage: usize,
    cookie: u64,
    color_address: usize,
    depth_address: usize,
) -> i32 {
    if ql_dx12_native_depth_binding_allowed(storage, cookie) == 0 {
        return INVALID;
    }
    let (index, device, device_cookie) =
        match render_target_begin(storage, cookie, TargetOperation::Bind) {
            Ok(v) => v,
            Err(status) => return status,
        };
    let color = match native_descriptors::retain_rtv(device, device_cookie, color_address) {
        Ok(v) => v,
        Err(status) => {
            binding_failed(index);
            return status;
        }
    };
    let depth = match native_descriptors::retain_dsv(device, device_cookie, depth_address) {
        Ok(v) => v,
        Err(status) => {
            native_descriptors::release_rtv(color);
            binding_failed(index);
            return status;
        }
    };
    if color.extent() != depth.extent()
        || color.sample_count() != depth.sample_count()
        || color.layer_count() != depth.layer_count()
        || color.adapter() != depth.adapter()
    {
        native_descriptors::release_rtv(depth);
        native_descriptors::release_rtv(color);
        binding_failed(index);
        return INVALID;
    }
    let status = unsafe { ql_dx12_native_parent_status(color.adapter()) };
    if status < 0 {
        native_descriptors::release_rtv(depth);
        native_descriptors::release_rtv(color);
        binding_failed(index);
        return status;
    }
    let mut operands = Some((color, depth));
    let committed = native_objects::with_device_admission(device, device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let list = &mut registry.lists[index];
        let (color, depth) = operands.take().expect("unique atomic OM operands");
        let old_color = core::mem::replace(&mut list.render_target, Some(color));
        let old_depth = core::mem::replace(&mut list.depth_target, Some(depth));
        list.operating = false;
        let old_extras = core::mem::replace(&mut list.extra_render_targets, [const { None }; 7]);
        Ok((old_color, old_depth, old_extras))
    });
    match committed {
        Ok((color, depth, extras)) => {
            release_extra_targets(extras);
            if let Some(d) = depth {
                native_descriptors::release_rtv(d);
            }
            if let Some(c) = color {
                native_descriptors::release_rtv(c);
            }
            0
        }
        Err(status) => {
            let (color, depth) = operands.expect("failed OM admission retains both operands");
            native_descriptors::release_rtv(depth);
            native_descriptors::release_rtv(color);
            binding_failed(index);
            status
        }
    }
}

/// Genuine OM binding is an atomic snapshot of all active descriptor
/// generations. Failed validation releases only candidates. Consumed draw nodes
/// retain their own references across subsequent unbinding and rebinding.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_mrt_bind(
    storage: usize,
    cookie: u64,
    count: u32,
    addresses: *const usize,
    single_range: u32,
    depth_address: usize,
) -> i32 {
    if count > 8 || single_range > 1 || (count != 0 && addresses.is_null()) {
        return INVALID;
    }
    if !with_registry(|r| {
        r.list(storage, cookie)
            .is_some_and(|i| r.lists[i].runtime_error != 0)
    }) {
        return INVALID;
    }
    let (index, device, device_cookie) =
        match render_target_begin(storage, cookie, TargetOperation::Bind) {
            Ok(v) => v,
            Err(e) => return e,
        };
    let adapter = with_registry(|r| {
        r.lists[index]
            .allocator
            .as_ref()
            .expect("live recording allocator")
            .adapter
    });
    let mut colors: [Option<RtvLease>; 8] = [const { None }; 8];
    let mut depth = None;
    let retained = (|| -> Result<(), i32> {
        let stride = if single_range != 0 && count != 0 {
            let stride = native_descriptors::ql_dx12_native_descriptor_increment(
                device,
                device_cookie,
                native_descriptors::HEAP_TYPE_RTV,
            );
            if stride == 0 {
                return Err(INVALID);
            }
            stride as usize
        } else {
            0
        };
        for i in 0..count as usize {
            let address = if single_range != 0 {
                unsafe { addresses.read() }
                    .checked_add(i.checked_mul(stride).ok_or(INVALID)?)
                    .ok_or(INVALID)?
            } else {
                unsafe { addresses.add(i).read() }
            };
            let target=native_descriptors::retain_rtv(device,device_cookie,address)?;
            if target.is_null(){native_descriptors::release_rtv(target);}else{colors[i]=Some(target);}
        }
        if depth_address != 0 {
            let target=native_descriptors::retain_dsv(device,device_cookie,depth_address)?;
            if target.is_null(){native_descriptors::release_rtv(target);}else{depth=Some(target);}
        }
        if let Some(first) = colors.iter().flatten().next().or(depth.as_ref()) {
            for target in colors.iter().flatten().chain(depth.iter()) {
                if target.extent() != first.extent()
                    || target.sample_count() != first.sample_count()
                    || target.layer_count() != first.layer_count()
                    || target.adapter() != first.adapter()
                {
                    return Err(INVALID);
                }
            }
            for i in 0..count as usize {
                if let Some(target)=colors[i].as_ref(){
                    for other in colors.iter().skip(i+1).flatten().chain(depth.iter()){
                        if target.overlaps(other){return Err(INVALID);}
                    }
                }
            }
        }
        let status = unsafe { ql_dx12_native_parent_status(adapter) };
        if status < 0 {
            return Err(status);
        }
        Ok(())
    })();
    let committed = retained.and_then(|()| {
        native_objects::with_device_admission(device, device_cookie, || {
            let list = unsafe { &mut (*REGISTRY.0.get()).lists[index] };
            let old_color = core::mem::replace(&mut list.render_target, colors[0].take());
            let mut extra: [Option<RtvLease>; 7] = [const { None }; 7];
            for i in 0..7 {
                extra[i] = colors[i + 1].take();
            }
            let old_extra = core::mem::replace(&mut list.extra_render_targets, extra);
            let old_depth = core::mem::replace(&mut list.depth_target, depth.take());
            list.operating = false;
            Ok((old_color, old_extra, old_depth))
        })
    });
    match committed {
        Ok((color, extra, depth)) => {
            release_extra_targets(extra);
            if let Some(value) = color {
                native_descriptors::release_rtv(value);
            }
            if let Some(value) = depth {
                native_descriptors::release_rtv(value);
            }
            0
        }
        Err(status) => {
            for value in colors.into_iter().flatten().chain(depth) {
                native_descriptors::release_rtv(value);
            }
            binding_failed(index);
            status
        }
    }
}

/// Genuine R0 OM stencil reference is independent dynamic graphics state. The
/// complete UINT is retained; the eight-bit stencil masks govern comparison.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_direct_set_stencil_reference(
    storage: usize,
    cookie: u64,
    reference: u32,
) -> i32 {
    direct_state_commit(storage, cookie, |list| {
        list.direct_state.stencil_reference = reference;
        Ok(())
    })
}

/// Original public resolve transitions share ordinary image state recording.
/// Resolving consumes the selected source/destination states; a return to RT is
/// an application choice rather than a command-list closing requirement.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_resolve_transition_record(storage:usize,cookie:u64,resource:usize,resource_cookie:u64,subresource:u32,before:u32,after:u32)->i32{
    if (before|after)&(RESOLVE_SOURCE|RESOLVE_DEST)==0{return INVALID;}
    ql_dx12_native_sampled_image_transition_record(storage,cookie,resource,resource_cookie,subresource,before,after)
}

/// Global visibility also covers overlapping resource aliases with distinct
/// logical identities. The GPU command needs no resource handle: borrowed
/// endpoints are validated during recording, then only the barrier is retained.

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_predication_record(storage:usize,cookie:u64,resource:usize,generation:u64,offset:u64,operation:u32)->i32{
    let acquired=with_registry(|r|{
        let index=r.list(storage,cookie).ok_or(INVALID)?;let list=&mut r.lists[index];
        if list.operating{return Err(BUSY);}
        if !public_work_stream(list)||list.bundle||list.phase!=Phase::Recording||operation>1||(resource==0&&generation!=0)||offset%8!=0{return Err(INVALID);}
        if list.graphics_stream.count==u32::MAX{return Err(NO_MEMORY);}
        let state=buffer_use_state_for(list,resource,generation,native_resources::INDIRECT_ARGUMENT);
        list.operating=true;Ok((index,list.device,list.device_cookie,state))
    });
    let (index,device,device_cookie,state)=match acquired{Ok(v)=>v,Err(e)=>return e};
    let source=if resource==0{None}else{match native_resources::retain_predicate_read(device,device_cookie,resource,generation,offset,state){Ok(v)=>Some(v),Err(e)=>{binding_failed(index);return e;}}};
    let mut work=GraphicsWork{kind:PREDICATE_SET,reserved:operation,..GraphicsWork::default()};
    if let Some(s)=&source{work.copy.source=s.token;work.copy.source_offset=s.offset;work.copy.bytes=8;}
    let node=unsafe{ql_dx12_native_recording_allocate(core::mem::size_of::<GraphicsRecording>())} as *mut GraphicsRecording;
    if node.is_null(){if let Some(s)=source{native_resources::release_indirect_read(s);}binding_failed(index);return NO_MEMORY;}
    let command=GraphicsRecording{next:0,active_query_next:0,work,pipeline:None,root:None,target:None,extra_targets:[const{None};7],depth:None,index:None,query:None,destination_write:None,image_clear:None,copy:None,texture_upload:None,image_state:0,copy_source_image:None,predicate_source:source,indirect:None,stream_output:[const{None};4],vertices:VertexBindings::new(),cbvs:CbvBindings::new()};
    unsafe{node.write(command);}
    let committed=native_objects::with_device_admission(device,device_cookie,||{let list=unsafe{&mut (*REGISTRY.0.get()).lists[index]};list.graphics_stream.append(node as usize);list.dispatched=true;list.operating=false;Ok(())});
    match committed{Ok(())=>0,Err(e)=>{release_graphics_recording(unsafe{node.read()});unsafe{ql_dx12_native_recording_free(node.cast());}binding_failed(index);e}}
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_marker_record(storage:usize,cookie:u64,marker:u64)->i32{
    let acquired=with_registry(|r|{
        let index=r.list(storage,cookie).ok_or(INVALID)?;let list=&mut r.lists[index];
        if list.operating{return Err(BUSY);}
        if !public_work_stream(list) || list.bundle || list.phase!=Phase::Recording{return Err(INVALID);}
        if list.graphics_stream.count==u32::MAX{return Err(NO_MEMORY);}
        let runtime=bundles::marker_runtime(list);list.operating=true;Ok((index,list.device,list.device_cookie,runtime))
    });
    let (index,device,device_cookie,runtime)=match acquired{Ok(v)=>v,Err(e)=>return e};
    let command=GraphicsRecording {
        next:0,active_query_next:0,pipeline:None,root:None,target:None,extra_targets:[const{None};7],depth:None,index:None,
        work:GraphicsWork{kind:HISTORY_MARKER,query:QueryWork{owner:marker,offset:runtime,..QueryWork::default()},..GraphicsWork::default()},query:None,destination_write:None,
        image_clear:None,copy:None,texture_upload:None,image_state:0,copy_source_image:None,predicate_source:None,indirect:None,
        stream_output:[const{None};4],vertices:VertexBindings::new(),cbvs:CbvBindings::new(),
    };
    let node=unsafe{ql_dx12_native_recording_allocate(core::mem::size_of::<GraphicsRecording>())} as *mut GraphicsRecording;
    if node.is_null(){binding_failed(index);return NO_MEMORY;}
    unsafe{node.write(command);}
    let committed=native_objects::with_device_admission(device,device_cookie,||{
        let list=unsafe{&mut (*REGISTRY.0.get()).lists[index]};
        list.graphics_stream.append(node as usize);list.dispatched=true;list.operating=false;Ok(())
    });
    match committed{Ok(())=>0,Err(e)=>{release_graphics_recording(unsafe{node.read()});unsafe{ql_dx12_native_recording_free(node.cast());}binding_failed(index);e}}
}

fn memory_barrier_record(storage:usize,cookie:u64,resources:&[(usize,u64)],copy_allowed:bool)->i32 {
    let acquired=with_registry(|r|{
        let index=r.list(storage,cookie).ok_or(INVALID)?;let list=&mut r.lists[index];
        if list.operating{return Err(BUSY);}
        if !public_work_stream(list) || list.phase!=Phase::Recording || (!copy_allowed && list.kind==Kind::Copy){return Err(INVALID);}
        if list.graphics_stream.count==u32::MAX{return Err(NO_MEMORY);}
        list.operating=true;Ok((index,list.device,list.device_cookie))
    });
    let (index,device,device_cookie)=match acquired{Ok(v)=>v,Err(e)=>return e};
    for &(resource,generation) in resources {
        let checked=if resource==0{if generation==0{Ok(())}else{Err(INVALID)}}
        else if native_images::ql_dx12_native_is_image_resource(resource,generation)!=0 {
            native_images::retain_recorded_image(device,device_cookie,resource,generation).map(native_images::release_initialized_image)
        }else{native_resources::retain_buffer_state(device,device_cookie,resource,generation).map(native_resources::release_buffer_state)};
        if let Err(e)=checked{binding_failed(index);return e;}
    }
    let command=GraphicsRecording {
        next:0,active_query_next:0,pipeline:None,root:None,target:None,extra_targets:[const{None};7],depth:None,index:None,
        work:GraphicsWork{kind:MEMORY_BARRIER,..GraphicsWork::default()},query:None,destination_write:None,
        image_clear:None,copy:None,texture_upload:None,image_state:0,copy_source_image:None,predicate_source:None,indirect:None,
        stream_output:[const{None};4],vertices:VertexBindings::new(),cbvs:CbvBindings::new(),
    };
    let node=unsafe{ql_dx12_native_recording_allocate(core::mem::size_of::<GraphicsRecording>())} as *mut GraphicsRecording;
    if node.is_null(){binding_failed(index);return NO_MEMORY;}
    unsafe{node.write(command);}
    let committed=native_objects::with_device_admission(device,device_cookie,||{
        let list=unsafe{&mut (*REGISTRY.0.get()).lists[index]};
        list.graphics_stream.append(node as usize);list.dispatched=true;list.operating=false;Ok(())
    });
    match committed {
        Ok(())=>0,
        Err(e)=>{release_graphics_recording(unsafe{node.read()});unsafe{ql_dx12_native_recording_free(node.cast());}binding_failed(index);e}
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_uav_barrier_record(storage:usize,cookie:u64,resource:usize,generation:u64)->i32 {
    memory_barrier_record(storage,cookie,&[(resource,generation)],false)
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_aliasing_barrier_record(storage:usize,cookie:u64,before:usize,before_cookie:u64,after:usize,after_cookie:u64)->i32 {
    let ledger_status = with_registry(|r| {
        let index = r.list(storage, cookie).ok_or(INVALID)?;
        let list = &mut r.lists[index];
        if list.operating {
            return Err(BUSY);
        }
        if !public_work_stream(list) || list.phase != Phase::Recording {
            return Err(INVALID);
        }
        let ledger = ensure_split_ledger_mut(list)?;
        ledger.record_aliasing(
            before,
            before_cookie,
            after,
            after_cookie,
            crate::native_command_streams::BARRIER_FLAG_NONE,
        )?;
        Ok(())
    });
    if let Err(e) = ledger_status {
        return e;
    }
    memory_barrier_record(storage,cookie,&[(before,before_cookie),(after,after_cookie)],true)
}

/// Unified R0 transition barrier entry point supporting `FLAG_NONE`,
/// `FLAG_BEGIN_ONLY`, and `FLAG_END_ONLY` split barriers in pure Rust.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_transition_barrier_record(
    storage: usize,
    cookie: u64,
    resource: usize,
    resource_cookie: u64,
    subresource: u32,
    before: u32,
    after: u32,
    flags: u32,
) -> i32 {
    let flags = match crate::native_command_streams::validate_transition_flags(flags) {
        Ok(f) => f,
        Err(e) => return e,
    };
    if resource == 0 || resource_cookie == 0 || before == after {
        return INVALID;
    }
    let is_image = native_images::ql_dx12_native_is_image_resource(resource, resource_cookie) != 0;
    let is_public = with_registry(|r| {
        r.list(storage, cookie)
            .is_some_and(|i| public_work_stream(&r.lists[i]))
    });
    if flags != crate::native_command_streams::BARRIER_FLAG_NONE && !is_public {
        return INVALID;
    }
    if is_public {
        let outcome = with_registry(|r| {
            let index = r.list(storage, cookie).ok_or(INVALID)?;
            let list = &mut r.lists[index];
            if list.operating {
                return Err(BUSY);
            }
            if list.phase != Phase::Recording {
                return Err(INVALID);
            }
            if !image_queue_states(list, before, after) {
                return Err(INVALID);
            }
            let ledger = ensure_split_ledger_mut(list)?;
            ledger.record_transition(resource, resource_cookie, subresource, before, after, flags)
        });
        let outcome = match outcome {
            Ok(v) => v,
            Err(e) => return e,
        };
        if outcome.emit_vulkan_barrier {
            let status = memory_barrier_record(storage, cookie, &[(resource, resource_cookie)], true);
            if status < 0 {
                return status;
            }
        }
        if !outcome.commit_state_transition {
            // BEGIN_ONLY validated resource, recorded open split in ledger, and emitted Vulkan barrier.
            return 0;
        }
    }
    if is_image {
        let states = before | after;
        if states & (RESOLVE_SOURCE | RESOLVE_DEST) != 0 {
            ql_dx12_native_resolve_transition_record(
                storage,
                cookie,
                resource,
                resource_cookie,
                subresource,
                before,
                after,
            )
        } else if states & (native_resources::COPY_SOURCE | native_resources::COPY_DEST) != 0 {
            ql_dx12_native_image_transition_record(
                storage,
                cookie,
                resource,
                resource_cookie,
                subresource,
                before,
                after,
            )
        } else {
            ql_dx12_native_sampled_image_transition_record(
                storage,
                cookie,
                resource,
                resource_cookie,
                subresource,
                before,
                after,
            )
        }
    } else {
        ql_dx12_native_buffer_transition_record(
            storage,
            cookie,
            resource,
            resource_cookie,
            subresource,
            before,
            after,
        )
    }
}

/// Shader, copy and resolve states may persist per subresource. Accepted
/// submissions publish the final logical state while per-use Vulkan barriers
/// preserve the internal attachment-layout boundary.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_sampled_image_transition_record(storage:usize,cookie:u64,resource:usize,resource_cookie:u64,subresource:u32,before:u32,after:u32)->i32{
    let legal=|state:u32|matches!(state,0|native_images::IMAGE_STATE_RENDER_TARGET|native_images::IMAGE_STATE_DEPTH_WRITE|native_resources::UNORDERED_ACCESS|native_resources::COPY_SOURCE|native_resources::COPY_DEST|RESOLVE_SOURCE|RESOLVE_DEST) || (state!=0 && state & !(native_resources::PIXEL_SHADER_RESOURCE|native_resources::NON_PIXEL_SHADER_RESOURCE|native_resources::COPY_SOURCE|native_images::IMAGE_STATE_DEPTH_READ)==0);
    if before==after || !legal(before) || !legal(after){return INVALID;}
    let owned=with_registry(|registry|{
        let index=registry.list(storage,cookie).ok_or(INVALID)?;let list=&mut registry.lists[index];
        if list.operating{return Err(BUSY);}
        if list.runtime_error==0 || !(list.kind==Kind::Compute || (matches!(list.kind,Kind::Direct|Kind::Copy) && (image_recording_base(list) || (list.kind==Kind::Direct && list.direct_mode==DirectMode::RenderTarget && list.resolve.is_some())))) || ((before|after)&(RESOLVE_SOURCE|RESOLVE_DEST)!=0 && list.kind!=Kind::Direct) || list.phase!=Phase::Recording || !image_queue_states(list,before,after){return Err(INVALID);}
        list.operating=true;Ok((index,list.device,list.device_cookie))
    });
    let (index,device,device_cookie)=match owned{Ok(v)=>v,Err(e)=>return e};
    let image=match native_images::retain_recorded_image(device,device_cookie,resource,resource_cookie){Ok(v)=>v,Err(e)=>{binding_failed(index);return e;}};
    if !image.supports_state(before) || !image.supports_state(after) || (subresource!=u32::MAX && subresource>=image.subresource_count()){native_images::release_initialized_image(image);binding_failed(index);return INVALID;}
    let mut candidate=Some(image);
    let committed=native_objects::with_device_admission(device,device_cookie,||{
        let list=unsafe{&mut (*REGISTRY.0.get()).lists[index]};
        let first=if subresource==u32::MAX{0}else{subresource};let count=if subresource==u32::MAX{candidate.as_ref().unwrap().subresource_count()}else{1};
        for sub in first..first+count{
            if recorded_image_state(list.sampled_states.tail,resource,resource_cookie,sub).is_some_and(|current|current!=before){return Err(INVALID);}
        }
        let memory=unsafe{ql_dx12_native_recording_allocate(core::mem::size_of::<SampledStateRecording>())} as *mut SampledStateRecording;
        if memory.is_null(){return Err(NO_MEMORY);}
        unsafe{memory.write(SampledStateRecording{next:0,previous:list.sampled_states.tail,image:candidate.take().unwrap(),resource,cookie:resource_cookie,current:after,subresource});
            if list.sampled_states.tail!=0{(*(list.sampled_states.tail as *mut SampledStateRecording)).next=memory as usize;}else{list.sampled_states.head=memory as usize;}}
        list.sampled_states.tail=memory as usize;
        list.operating=false;Ok(())
    });
    if let Some(image)=candidate{native_images::release_initialized_image(image);}
    match committed{Ok(())=>0,Err(e)=>{binding_failed(index);e}}
}

/// Immutable command-local buffer states preserve earlier consumed snapshots.
/// Public lists may end in any implemented state; private transactions retain
/// their closed round trip. Actual backend dependencies order consuming uses;
/// resetting a recording never fabricates execution or completion.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_buffer_transition_record(
    storage: usize,
    cookie: u64,
    resource: usize,
    resource_cookie: u64,
    subresource: u32,
    before: u32,
    after: u32,
) -> i32 {
    let read_state = |state: u32| state != 0 && state & !native_resources::GENERIC_READ == 0;
    let shader_state = |state: u32| {
        (state != native_resources::COPY_SOURCE && read_state(state))
            || state == native_resources::UNORDERED_ACCESS
            || state == crate::native_command_streams::STATE_STREAM_OUT
    };
    if !matches!(subresource, 0 | u32::MAX)
        || before == after
        || (!matches!(
            before,
            0 | native_resources::COPY_SOURCE | native_resources::COPY_DEST
        ) && !shader_state(before))
        || (!matches!(
            after,
            0 | native_resources::COPY_SOURCE | native_resources::COPY_DEST
        ) && !shader_state(after))
    {
        return INVALID;
    }
    let acquired = with_registry(|registry| {
        let index = registry.list(storage, cookie).ok_or(INVALID)?;
        let list = &mut registry.lists[index];
        if list.operating {
            return Err(BUSY);
        }
        if list.kind == Kind::Copy && !image_queue_states(list, before, after) {
            return Err(INVALID);
        }
        let graphics = list.runtime_error != 0
            && ((list.kind == Kind::Direct
                && matches!(list.direct_mode, DirectMode::Draw | DirectMode::BufferCopy))
                || list.kind == Kind::Compute
                || (list.kind == Kind::Copy && public_work_stream(list)))
            && (public_work_stream(list)
                || shader_state(before)
                || shader_state(after)
                || !buffer_copy_allowed(list));
        if (!buffer_copy_allowed(list) && !graphics)
            || list.runtime_error == 0
            || list.phase != Phase::Recording
            || (!graphics && (shader_state(before) || shader_state(after)))
        {
            return Err(INVALID);
        }
        let previous = recorded_buffer_point(list.buffer_states.tail, resource, resource_cookie);
        let post_copy = list.dispatched && !graphics;
        if let Some((current, initial)) = previous {
            if list.dispatched && !graphics && after != initial && initial != 0 {
                return Err(INVALID);
            }
            if current != before
                && !(current == 0 && native_resources::promotable_buffer_state(before))
            {
                return Err(INVALID);
            }
        }
        let existing = previous.is_some();
        list.operating = true;
        Ok((
            index,
            list.device,
            list.device_cookie,
            existing,
            graphics,
            post_copy,
        ))
    });
    let (index, device, device_cookie, existing, graphics, post_copy) = match acquired {
        Ok(v) => v,
        Err(s) => return s,
    };
    let owner = match native_resources::retain_buffer_state(
        device,
        device_cookie,
        resource,
        resource_cookie,
    ) {
        Ok(owner) => owner,
        Err(status) => {
            binding_failed(index);
            return status;
        }
    };
    if !existing
        && !with_registry(|r| public_work_stream(&r.lists[index]))
        && owner.initial != before
        && !(owner.initial == 0 && native_resources::promotable_buffer_state(before))
    {
        native_resources::release_buffer_state(owner);
        binding_failed(index);
        return INVALID;
    }
    if !existing && post_copy && owner.initial != 0 {
        native_resources::release_buffer_state(owner);
        binding_failed(index);
        return INVALID;
    }
    let memory =
        unsafe { ql_dx12_native_recording_allocate(core::mem::size_of::<BufferStateRecording>()) }
            as *mut BufferStateRecording;
    if memory.is_null() {
        native_resources::release_buffer_state(owner);
        binding_failed(index);
        return NO_MEMORY;
    }
    unsafe {
        memory.write(BufferStateRecording {
            next: 0,
            previous: 0,
            owner,
            current: after,
        });
    }
    let result = native_objects::with_device_admission(device, device_cookie, || {
        let list = unsafe { &mut (*REGISTRY.0.get()).lists[index] };
        assert!(list.cookie == cookie && list.operating && list.phase == Phase::Recording);
        list.buffer_states.append(memory as usize);
        if !graphics {
            select_buffer_copy(list);
        }
        list.operating = false;
        Ok(())
    });
    match result {
        Ok(()) => 0,
        Err(status) => {
            let state = unsafe { memory.read() };
            unsafe {
                ql_dx12_native_recording_free(memory.cast());
            }
            native_resources::release_buffer_state(state.owner);
            binding_failed(index);
            status
        }
    }
}
/// Genuine dynamic blend factors use exact by-value caller bits; null/default
/// normalization is in C. State commits use the same native fault/phase admission
/// as other dynamic graphics fields and move with exact recording generations.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_direct_set_blend_constants(
    storage: usize,
    cookie: u64,
    constants: *const BlendConstants,
) -> i32 {
    if constants.is_null() {
        return INVALID;
    }
    let snapshot = unsafe { constants.read() };
    direct_state_commit(storage, cookie, |list| {
        list.blend_constants = snapshot;
        Ok(())
    })
}

// A paired whole-image transaction owns both original initialized generations.
// ResourceCopy consumes their states; both explicit closing barriers are required
// before Close. No unobserved intermediate layout persists across submissions.
fn image_copy_operands(
    list: &List,
) -> Option<(&ImageTransitionRecording, &ImageTransitionRecording)> {
    let a = list.image_transition.as_ref()?;
    let b = list.image_copy_peer.as_ref()?;
    if a.copy_state == native_resources::COPY_SOURCE && b.copy_state == native_resources::COPY_DEST
    {
        Some((a, b))
    } else if b.copy_state == native_resources::COPY_SOURCE
        && a.copy_state == native_resources::COPY_DEST
    {
        Some((b, a))
    } else {
        None
    }
}
fn whole_image_range(entry: &ImageTransitionRecording) -> bool {
    entry.layer
        == if entry.image.array_layers() == 1 && entry.image.mip_levels()==1 {
            0
        } else {
            u32::MAX
        }
}
fn image_copy_closed(list: &List) -> bool {
    list.image_copy_recorded
        && image_copy_operands(list)
            .is_some_and(|(source, destination)| (source.closed && destination.closed) || (list.runtime_error!=0 && whole_image_range(source) && whole_image_range(destination)))
}
fn image_copy_transition(
    storage: usize,
    cookie: u64,
    resource: usize,
    resource_cookie: u64,
    subresource: u32,
    before: u32,
    after: u32,
) -> i32 {
    let acquired = with_registry(|registry| {
        let index = registry.list(storage, cookie).ok_or(INVALID)?;
        let list = &mut registry.lists[index];
        if list.operating {
            return Err(BUSY);
        }
        if !matches!(list.kind,Kind::Direct|Kind::Copy)
            || list.runtime_error == 0
            || list.phase != Phase::Recording
            || !matches!(
                list.direct_mode,
                DirectMode::ImageTransition | DirectMode::ImageUpload | DirectMode::ImageCopy
            )
        {
            return Err(INVALID);
        }
        if !image_queue_states(list,before,after){return Err(INVALID);}
        let first = list.image_transition.as_ref().ok_or(INVALID)?;
        if first.upload.is_some() || first.readback.is_some() {
            return Err(INVALID);
        }
        if before==after{return Err(INVALID);}
        let closing=first.resource==resource || list.image_copy_peer.as_ref().is_some_and(|entry|entry.resource==resource);
        let target = if closing {
            if !list.image_copy_recorded {
                return Err(INVALID);
            }
            let (slot, entry) = if first.resource == resource {
                (0, first)
            } else {
                (1, list.image_copy_peer.as_ref().ok_or(INVALID)?)
            };
            if entry.closed
                || entry.resource != resource
                || entry.cookie != resource_cookie
                || before != entry.copy_state
                || !entry.image.supports_state(after)
                || transition_layer(&entry.image, subresource) != Some(entry.layer)
            {
                return Err(INVALID);
            }
            slot
        } else {
            if list.image_copy_recorded
                || first.closed
                || list.image_copy_peer.is_some()
                || first.resource == resource
                || !whole_image_range(first)
                || !matches!(
                    after,
                    native_resources::COPY_SOURCE | native_resources::COPY_DEST
                )
                || after == first.copy_state
            {
                return Err(INVALID);
            }
            1
        };
        list.operating = true;
        Ok((index, list.device, list.device_cookie, closing, target))
    });
    let (index, device, device_cookie, closing, target) = match acquired {
        Ok(v) => v,
        Err(status) => return status,
    };
    let mut candidate = if closing {
        None
    } else {
        match native_images::retain_recorded_image(
            device,
            device_cookie,
            resource,
            resource_cookie,
        ) {
            Ok(image) => Some(image),
            Err(status) => {
                binding_failed(index);
                return status;
            }
        }
    };
    let layer = if let Some(image) = candidate.as_ref() {
        let layer = transition_layer(image, subresource);
        if image.is_depth() || !image.supports_state(before)
            || layer
                != Some(if image.array_layers() == 1 && image.mip_levels()==1 {
                    0
                } else {
                    u32::MAX
                })
        {
            native_images::release_initialized_image(candidate.take().unwrap());
            binding_failed(index);
            return INVALID;
        }
        layer.unwrap()
    } else {
        0
    };
    let committed = native_objects::with_device_admission(device, device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let list = &mut registry.lists[index];
        if closing {
            if target == 0 {
                let entry=list.image_transition.as_mut().unwrap();entry.closed=true;entry.final_state=after;
            } else {
                let entry=list.image_copy_peer.as_mut().unwrap();entry.closed=true;entry.final_state=after;
            }
        } else {
            list.image_copy_peer = Some(ImageTransitionRecording {
                copy_state: after,boundary_state:before,final_state:if list.runtime_error!=0{after}else{before},
                image: candidate.take().unwrap(),
                resource,
                cookie: resource_cookie,
                layer,
                closed: false,
                readback: None,
                upload: None,
            });
            list.direct_mode = DirectMode::ImageCopy;
        }
        list.operating = false;
        Ok(())
    });
    match committed {
        Ok(()) => 0,
        Err(status) => {
            if let Some(image) = candidate {
                native_images::release_initialized_image(image);
            }
            binding_failed(index);
            status
        }
    }
}
fn record_shared_image_copy(
    storage: usize,
    cookie: u64,
    source: usize,
    source_cookie: u64,
    destination: usize,
    destination_cookie: u64,
) -> i32 {
    if source == destination {
        return INVALID;
    }
    let acquired = with_registry(|r| {
        let index = r.list(storage, cookie).ok_or(INVALID)?;
        let list = &mut r.lists[index];
        if list.operating {
            return Err(BUSY);
        }
        if !public_work_stream(list)
            || list.phase != Phase::Recording
        {
            return Err(INVALID);
        }
        list.operating = true;
        Ok((index, list.device, list.device_cookie))
    });
    let (index, device, device_cookie) = match acquired {
        Ok(v) => v,
        Err(e) => return e,
    };
    let src =
        match native_images::retain_recorded_image(device, device_cookie, source, source_cookie)
        {
            Ok(v) => v,
            Err(e) => {
                binding_failed(index);
                return e;
            }
        };
    let dst = match native_images::retain_recorded_image(
        device,
        device_cookie,
        destination,
        destination_cookie,
    ) {
        Ok(v) => v,
        Err(e) => {
            native_images::release_initialized_image(src);
            binding_failed(index);
            return e;
        }
    };
    let reinterpret=native_images::formats::reinterpret_copy_compatible(src.format(),dst.format());
    let extents=if reinterpret {
        (0..src.mip_levels()).all(|mip|{
            match (src.subresource_extent(u64::from(mip)),dst.subresource_extent(u64::from(mip))) {
                (Some(a),Some(b))=>native_images::formats::reinterpret_copy_extent(src.format(),dst.format(),a.0,a.1)==Some((b.0,b.1)),_=>false,
            }
        })
    }else{src.extent()==dst.extent()};
    let compatible = (src.copy_format_compatible(&dst)||reinterpret)
        && src.resource_type() == dst.resource_type()
        && extents
        && src.depth() == dst.depth()
        && src.array_layers() == dst.array_layers()
        && src.sample_count() == dst.sample_count()
        && src.sample_quality() == dst.sample_quality()
        && src.mip_levels() == dst.mip_levels();
    let states = if compatible {
        native_objects::with_device_admission(device, device_cookie, || {
            let list = unsafe { &(*REGISTRY.0.get()).lists[index] };
            for (image, resource, generation, required) in [
                (&src, source, source_cookie, native_resources::COPY_SOURCE),
                (
                    &dst,
                    destination,
                    destination_cookie,
                    native_resources::COPY_DEST,
                ),
            ] {
                for sub in 0..image.subresource_count() {
                    let state = image_use_state_at(list, image, resource, generation, sub, required);
                    if state != 0 && state & required != required {
                        return Err(INVALID);
                    }
                }
            }
            Ok(())
        })
    } else {
        Err(INVALID)
    };
    if let Err(e) = states {
        native_images::release_initialized_image(src);
        native_images::release_initialized_image(dst);
        binding_failed(index);
        return e;
    }
    let work = GraphicsWork {
        kind: IMAGE_COPY,
        image_copy: ImageCopyWork {
            source: src.token(),
            destination: dst.token(),
        },
        ..GraphicsWork::default()
    };
    append_image_pair_work(index,device,device_cookie,src,dst,(destination,destination_cookie),u32::MAX,native_resources::COPY_DEST,work)
}

fn append_image_pair_work(index:usize,device:usize,device_cookie:u64,src:ImageLease,dst:ImageLease,destination_identity:(usize,u64),destination_subresource:u32,destination_state:u32,work:GraphicsWork)->i32{
    let mut command = GraphicsRecording {
        next: 0,active_query_next:0,
        pipeline: None,
        root: None,
        target: None,
        extra_targets: [const { None }; 7],
        depth: None,
        index: None,
        work,
        query: None,
        destination_write: None,
        image_clear: None,
        copy: None,
        texture_upload: None,
        image_state:0,copy_source_image: Some(src),predicate_source:None,
        indirect: None,
        stream_output: [const { None }; 4],
        vertices: VertexBindings::new(),
        cbvs: CbvBindings::new(),
    };
    let state = SampledStateRecording {
        next: 0,
        previous: 0,
        image: dst,
        resource: destination_identity.0,
        cookie: destination_identity.1,
        current: destination_state,
        subresource: destination_subresource,
    };
    let point =
        unsafe { ql_dx12_native_recording_allocate(core::mem::size_of::<SampledStateRecording>()) }
            as *mut SampledStateRecording;
    let memory =
        unsafe { ql_dx12_native_recording_allocate(core::mem::size_of::<GraphicsRecording>()) }
            as *mut GraphicsRecording;
    if point.is_null() || memory.is_null() {
        if !point.is_null() {
            unsafe {
                ql_dx12_native_recording_free(point.cast());
            }
        }
        if !memory.is_null() {
            unsafe {
                ql_dx12_native_recording_free(memory.cast());
            }
        }
        native_images::release_initialized_image(state.image);
        release_graphics_recording(command);
        binding_failed(index);
        return NO_MEMORY;
    }
    command.image_state=point as usize;
    unsafe {
        point.write(state);
        memory.write(command);
    }
    let result = native_objects::with_device_admission(device, device_cookie, || {
        let list = unsafe { &mut (*REGISTRY.0.get()).lists[index] };
        assert!(list.operating && list.phase == Phase::Recording);
        unsafe {
            (*point).previous = list.sampled_states.tail;
            if list.sampled_states.tail != 0 {
                (*(list.sampled_states.tail as *mut SampledStateRecording)).next = point as usize;
            } else {
                list.sampled_states.head = point as usize;
            }
        }
        list.sampled_states.tail = point as usize;
        list.graphics_stream.append(memory as usize);
        // An internal Present copy is unconditional and preserves COMMON.
        if work.kind==IMAGE_BLIT && destination_state==0 {unsafe{(*memory).work.predicate=0;}}
        list.dispatched = true;
        list.operating = false;
        Ok(())
    });
    match result {
        Ok(()) => 0,
        Err(e) => {
            native_images::release_initialized_image(unsafe { point.read() }.image);
            release_graphics_recording(unsafe { memory.read() });
            unsafe {
                ql_dx12_native_recording_free(point.cast());
                ql_dx12_native_recording_free(memory.cast());
            }
            binding_failed(index);
            e
        }
    }
}
fn prepare_initial_whole_image_copy(storage:usize,cookie:u64,source:usize,source_cookie:u64,destination:usize,destination_cookie:u64)->Result<(),i32>{
    if source==destination{return Err(INVALID);}
    let (index,device,device_cookie)=with_registry(|registry|{
        let index=registry.list(storage,cookie).ok_or(INVALID)?;let list=&mut registry.lists[index];
        if list.operating{return Err(BUSY);}
        if list.runtime_error==0 || !matches!(list.kind,Kind::Direct|Kind::Copy) || list.phase!=Phase::Recording || list.dispatched || list.copy.is_some() || list.graphics_stream.count!=0 || list.image_copy_peer.is_some() || !matches!(list.direct_mode,DirectMode::Draw|DirectMode::ImageTransition|DirectMode::ImageUpload|DirectMode::State){return Err(INVALID);}
        if list.image_transition.as_ref().is_some_and(|entry|entry.closed || entry.upload.is_some() || entry.readback.is_some()){return Err(INVALID);}
        list.operating=true;Ok((index,list.device,list.device_cookie))
    })?;
    let resources=[(source,source_cookie,native_resources::COPY_SOURCE),(destination,destination_cookie,native_resources::COPY_DEST)];let mut images:[Option<ImageLease>;2]=[None,None];
    for i in 0..2{match native_images::retain_recorded_image(device,device_cookie,resources[i].0,resources[i].1){Ok(image)=>images[i]=Some(image),Err(status)=>{for image in images.into_iter().flatten(){native_images::release_initialized_image(image);}binding_failed(index);return Err(status);}}}
    let result=native_objects::with_device_admission(device,device_cookie,||{
        let list=unsafe{&mut (*REGISTRY.0.get()).lists[index]};
        let mut states=[0u32;2];
        for i in 0..2{
            let image=images[i].as_ref().unwrap();if image.is_depth(){return Err(NO_INTERFACE);}
            let current=if let Some(entry)=list.image_transition.as_ref().filter(|entry|entry.resource==resources[i].0 && entry.cookie==resources[i].1){
                if !whole_image_range(entry){return Err(INVALID);}entry.copy_state
            }else{image_uniform_state(list,image,resources[i].0,resources[i].1).ok_or(INVALID)?};
            if current!=0 && current&resources[i].2!=resources[i].2{return Err(INVALID);}states[i]=current;
        }
        let entry=|i:usize,image:ImageLease|{let layer=if image.array_layers()==1 && image.mip_levels()==1{0}else{u32::MAX};ImageTransitionRecording{copy_state:resources[i].2,boundary_state:states[i],final_state:if i==0{states[i]}else{resources[i].2},image,resource:resources[i].0,cookie:resources[i].1,layer,closed:false,readback:None,upload:None}};
        if let Some(first)=list.image_transition.as_ref(){
            let peer=if first.resource==source && first.cookie==source_cookie{1}else if first.resource==destination && first.cookie==destination_cookie{0}else{return Err(INVALID);};
            list.image_copy_peer=Some(entry(peer,images[peer].take().unwrap()));
        }else{list.image_transition=Some(entry(0,images[0].take().unwrap()));list.image_copy_peer=Some(entry(1,images[1].take().unwrap()));}
        list.direct_mode=DirectMode::ImageCopy;list.operating=false;Ok(())
    });
    for image in images.into_iter().flatten(){native_images::release_initialized_image(image);}
    if result.is_err(){binding_failed(index);}result
}

fn record_image_copy(
    storage: usize,
    cookie: u64,
    source: usize,
    source_cookie: u64,
    destination: usize,
    destination_cookie: u64,
) -> i32 {
    let owner = with_registry(|registry| {
        let index = registry.list(storage, cookie).ok_or(INVALID)?;
        let list = &registry.lists[index];
        Ok((index, list.device, list.device_cookie))
    });
    let (index, device, device_cookie) = match owner {
        Ok(v) => v,
        Err(status) => return status,
    };
    native_objects::with_device_admission(device, device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let list = &mut registry.lists[index];
        if list.cookie != cookie
            || list.operating
            || list.phase != Phase::Recording
            || list.direct_mode != DirectMode::ImageCopy
            || list.image_copy_recorded
        {
            return Err(INVALID);
        }
        let (src, dst) = image_copy_operands(list).ok_or(INVALID)?;
        if src.closed
            || dst.closed
            || src.resource != source
            || src.cookie != source_cookie
            || dst.resource != destination
            || dst.cookie != destination_cookie
            || !whole_image_range(src)
            || !whole_image_range(dst)
            || src.image.adapter() != dst.image.adapter()
            || src.image.format() != dst.image.format()
            || src.image.resource_type() != dst.image.resource_type()
            || src.image.extent() != dst.image.extent()
            || src.image.depth() != dst.image.depth()
            || src.image.array_layers() != dst.image.array_layers()
            || src.image.sample_count() != dst.image.sample_count()
            || src.image.mip_levels()!=dst.image.mip_levels()
        {
            return Err(INVALID);
        }
        list.image_copy_recorded = true;
        Ok(())
    })
    .map_or_else(|status| status, |()| 0)
}

fn index_stride(format: u32) -> Option<u64> {
    match format {
        57 => Some(2),
        42 => Some(4),
        _ => None,
    }
}
fn indexed_work(list: &List) -> Result<Option<IndexedWork>, i32> {
    let Some(args) = list.indexed_arguments else {
        return Ok(None);
    };
    let binding = list.index_binding.as_ref().ok_or(INVALID)?;
    Ok(Some(IndexedWork {
        buffer_token: binding.range.token,
        offset: binding.range.offset,
        bytes: binding.range.bytes,
        format: binding.format,
        count: args.count,
        instances: args.instances,
        first_index: args.first_index,
        base_vertex: args.base_vertex,
        first_instance: args.first_instance,
        ..IndexedWork::default()
    }))
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_direct_set_index_buffer(
    storage: usize,
    cookie: u64,
    address: u64,
    bytes: u32,
    format: u32,
    unbind: u32,
) -> i32 {
    if unbind > 1 || (unbind == 0 && index_stride(format).is_none()) {
        return INVALID;
    }
    let (index, device, device_cookie) = match binding_begin(storage, cookie, Kind::Direct) {
        Ok(v) => v,
        Err(status) => return status,
    };
    let genuine = with_registry(|registry| {
        let list = &registry.lists[index];
        list.runtime_error != 0 && list.direct_mode == DirectMode::Draw
    });
    if !genuine {
        binding_failed(index);
        return NO_INTERFACE;
    }
    let mut candidate = if unbind == 1 {
        None
    } else {
        let range = match native_resources::retain_buffer_range(
            device,
            device_cookie,
            address,
            u64::from(bytes),
        ) {
            Ok(lease) => lease,
            Err(status) => {
                binding_failed(index);
                return status;
            }
        };
        if range.offset % index_stride(format).unwrap() != 0 {
            native_resources::release_buffer_range(range);
            binding_failed(index);
            return INVALID;
        }
        Some(IndexBinding { range, format })
    };
    let committed = native_objects::with_device_admission(device, device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let list = &mut registry.lists[index];
        let previous = core::mem::replace(&mut list.index_binding, candidate.take());
        list.operating = false;
        Ok(previous)
    });
    match committed {
        Ok(previous) => {
            if let Some(binding) = previous {
                native_resources::release_buffer_range(binding.range);
            }
            0
        }
        Err(status) => {
            if let Some(binding) = candidate {
                native_resources::release_buffer_range(binding.range);
            }
            binding_failed(index);
            status
        }
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_draw_indexed_record(
    storage: usize,
    cookie: u64,
    count: u32,
    instances: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
) -> i32 {
    if genuine_draw_list(storage, cookie) {
        return record_graphics_command(
            storage,
            cookie,
            DrawArguments::default(),
            Some(IndexedArguments {
                count,
                instances,
                first_index,
                base_vertex,
                first_instance,
            }),
            None,
        );
    }
    direct_state_commit(storage, cookie, |list| {
        if list.runtime_error == 0 || !graphics_ready(list) {
            return Err(INVALID);
        }
        let binding = list.index_binding.as_ref().ok_or(INVALID)?;
        let range = &binding.range;
        let state =
            buffer_use_state_for(list,range.resource,range.resource_cookie,native_resources::INDEX_BUFFER).unwrap_or(range.initial);
        if !native_resources::buffer_state_allows(range.kind, state, native_resources::INDEX_BUFFER)
            || u64::from(first_index)
                .checked_add(u64::from(count))
                .and_then(|end| end.checked_mul(index_stride(binding.format)?))
                .is_none_or(|bytes| bytes > range.bytes)
        {
            return Err(INVALID);
        }
        list.indexed_arguments = Some(IndexedArguments {
            count,
            instances,
            first_index,
            base_vertex,
            first_instance,
        });
        list.dispatched = true;
        Ok(())
    })
}

/// Snapshot the official IA view array only during this callback. Build every
/// candidate outside the lock before replacing any current slot generation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_direct_set_vertex_buffers(
    storage: usize,
    cookie: u64,
    start: u32,
    count: u32,
    views: *const VertexViewInput,
) -> i32 {
    if start > 32 || count > 32 - start {
        return INVALID;
    }
    let (index, device, device_cookie) = match binding_begin(storage, cookie, Kind::Direct) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let genuine = with_registry(|r| {
        r.lists[index].runtime_error != 0 && r.lists[index].direct_mode == DirectMode::Draw
    });
    if !genuine {
        binding_failed(index);
        return NO_INTERFACE;
    }
    let mut candidate = VertexBindings::new();
    let retained = (|| -> Result<(), i32> {
        for slot in 0..count {
            if views.is_null() {
                continue;
            }
            let view = unsafe { views.add(slot as usize).read() };
            if view.address == 0 && view.bytes == 0 {
                continue;
            }
            if view.stride > 2048 {
                return Err(INVALID);
            }
            candidate.append(retain_vertex_binding(
                device,
                device_cookie,
                start + slot,
                view,
            )?);
        }
        Ok(())
    })();
    if let Err(status) = retained {
        release_vertex_bindings(candidate);
        binding_failed(index);
        return status;
    }
    let mut candidate = Some(candidate);
    let committed = native_objects::with_device_admission(device, device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let list = &mut registry.lists[index];
        let old = core::mem::take(&mut list.vertex_bindings);
        let mut next = old.head;
        let mut removed = VertexBindings::new();
        for _ in 0..old.count {
            let node = next;
            let entry = unsafe { &*(node as *const VertexBindingNode) };
            next = entry.next;
            let slot = entry.work.slot;
            if slot >= start && slot < start + count {
                removed.append(node);
            } else {
                list.vertex_bindings.append(node);
            }
        }
        assert!(next == 0);
        let owned = candidate.take().unwrap();
        next = owned.head;
        for _ in 0..owned.count {
            let node = next;
            next = unsafe { (*(node as *const VertexBindingNode)).next };
            list.vertex_bindings.append(node);
        }
        assert!(next == 0);
        list.operating = false;
        Ok(removed)
    });
    match committed {
        Ok(old) => {
            release_vertex_bindings(old);
            0
        }
        Err(status) => {
            release_vertex_bindings(candidate.unwrap());
            binding_failed(index);
            status
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_set_descriptor_heaps(
    storage: usize, cookie: u64, first: usize, first_cookie: u64, second: usize, second_cookie: u64,
) -> i32 {
    let kind = match with_registry(|registry| {
        registry
            .list(storage, cookie)
            .map(|i| registry.lists[i].kind)
    }) {
        Some(kind @ (Kind::Direct | Kind::Compute)) => kind,
        _ => return INVALID,
    };
    let (index, device, device_cookie) = match binding_begin(storage, cookie, kind) {
        Ok(v) => v,
        Err(e) => return e,
    };
    if with_registry(|registry| registry.lists[index].runtime_error == 0) {
        binding_failed(index);
        return NO_INTERFACE;
    }
    let mut candidate = [None, None];
    for (heap, heap_cookie) in [(first, first_cookie), (second, second_cookie)] {
        if heap == 0 {
            continue;
        }
        let retained = native_descriptors::retain_shader_heap(device, device_cookie, heap, heap_cookie);
        let status = match retained {
            Ok((kind, lease)) if candidate[kind as usize].is_none() => {
                candidate[kind as usize] = Some(lease);
                continue;
            }
            Ok((_, duplicate)) => {
                native_descriptors::release_shader_heap(duplicate);
                INVALID
            }
            Err(status) => status,
        };
        for lease in candidate.into_iter().flatten() {
            native_descriptors::release_shader_heap(lease);
        }
        binding_failed(index);
        return status;
    }
    let result = native_objects::with_device_admission(device, device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let list = &mut registry.lists[index];
        if !list.shader_heaps.iter().zip(&candidate).all(|(old, new)| match (old, new) {
            (Some(a), Some(b)) => a.same_owner(b),
            (None, None) => true,
            _ => false,
        }) {
            list.table_handles = [0; 64];
            list.other_root.tables = [0;64];
        }
        core::mem::swap(&mut list.shader_heaps, &mut candidate);
        list.operating = false;
        Ok(())
    });
    for lease in candidate.into_iter().flatten() {
        native_descriptors::release_shader_heap(lease);
    }
    if let Err(status) = result {
        binding_failed(index);
        return status;
    }
    0
}

fn retain_table_binding(
    identity: native_descriptors::ShaderHeapIdentity,
    parameter: u32,
    binding: u32,
    handle: u64,
    offset: u32,
    kind: u32, required_state: u32, shader_stride: u16, shader_format: u16,shader_image_shape:u16,access:u16,sampler_comparison:Option<bool>,
    required_bytes: u32,
    states: usize,
    image_states:usize,
    public_image_states:bool,
) -> Result<usize, i32> {
    let heap = native_descriptors::retain_shader_heap_identity(identity)?;
    let memory =
        unsafe { ql_dx12_native_recording_allocate(core::mem::size_of::<CbvBindingNode>()) }
            as *mut CbvBindingNode;
    if memory.is_null() {
        native_descriptors::release_shader_heap(heap);
        return Err(NO_MEMORY);
    }
    unsafe {
        memory.write(CbvBindingNode {
            next: 0,
            work: CbvWork {
                parameter,
                word_offset: binding,
                required_bytes,
                kind: if kind==21{21}else if kind==20{20}else if kind==18{17}else if kind==17{16}else if kind == 13 { 13 } else if kind == 11 { 11 } else if kind == 9 { 6 } else if kind == 8 { 8 } else if kind == 5 { 5 } else { kind - 3 },
                ..CbvWork::default()
            },
            range: None,
            slot: None,
            sampled_slot: None,
            static_root:None,
            counter_fault:CounterFaultIdentity::default(),
            table: Some(TableKey {
                shader_stride,
                shader_format,
                shader_image_shape,
                access,
                sampler_comparison,
                array_element:0,
                required_state,
                heap,
                handle,
                offset,
                states,
                image_states,
                public_image_states,
            }),
        });
    }
    Ok(memory as usize)
}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_root_descriptor_table(
    storage: usize,
    cookie: u64,
    parameter: u32,
    handle: u64,
    graphics: u8,
) -> i32 {
    let kind = match graphics {
        0 => Kind::Compute,
        1 => Kind::Direct,
        _ => return INVALID,
    };
    let (index, device, device_cookie) = match binding_begin(storage, cookie, kind) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let result = native_objects::with_device_admission(device, device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let list = &mut registry.lists[index];
        if list.runtime_error == 0 || (kind == Kind::Direct && list.direct_mode != DirectMode::Draw)
        {
            return Err(NO_INTERFACE);
        }
        let plan = list.root.as_ref().ok_or(INVALID)?.plan();
        if parameter >= plan.root_count || !matches!(plan.parameters[parameter as usize].kind, 5..=10|12|13) {
            return Err(INVALID);
        }
        let heap_type = if matches!(plan.parameters[parameter as usize].kind,8|10) {
            native_descriptors::HEAP_TYPE_SAMPLER
        } else {
            native_descriptors::HEAP_TYPE_RESOURCE
        };
        let heap = list.shader_heaps[heap_type as usize].as_ref().ok_or(INVALID)?;
        let extent=list.root.as_ref().unwrap().table_extent(parameter)?;
        if let Some(last)=extent{if !unsafe{heap.contains_locked(handle,last)}{return Err(INVALID);}}
        if extent.is_none() && plan.parameters[..plan.count as usize].iter().enumerate().any(|(slot, binding)| {
            matches!(binding.kind, 5..=10|12|13) && u32::from(plan.table_parameter[slot]) == parameter
                && binding.words.checked_add(u32::from(plan.range_counts[slot].max(1))-1).is_none_or(|last|!unsafe { heap.contains_locked(handle,last) })
        }) {
            return Err(INVALID);
        }
        list.table_handles[parameter as usize] = handle;
        list.operating = false;
        Ok(())
    });
    match result {
        Ok(()) => 0,
        Err(e) => {
            binding_failed(index);
            e
        }
    }
}

fn hydrate_table_chain(device: usize, cookie: u64, bindings: &mut CbvBindings) -> Result<(), i32> {
    let mut next = bindings.head;
    for _ in 0..bindings.count {
        let node = unsafe { &mut *(next as *mut CbvBindingNode) };
        next = node.next;
        if node.table.is_none() {
            if let Some(range)=node.range.as_ref(){
                let (token,offset)=native_resources::resolve_buffer_range(range)?;
                node.work.buffer_token=token;node.work.offset=offset;
            }
            continue;
        }
        assert!(
            node.slot.is_none() && node.sampled_slot.is_none() && node.range.is_none(),
            "table contents are acquired afresh for each submission"
        );
        let key = node
            .table
            .as_ref()
            .expect("recorded table owns heap identity");
        if matches!(node.work.kind, 6 | 8 |17) {
            node.work.offset=u64::from(key.array_element);
            let slot = native_descriptors::retain_sampled_slot_with_access_mode(&key.heap,key.handle,key.offset,node.work.kind == 8,key.shader_image_shape,key.sampler_comparison,node.work.kind==17,key.shader_format,key.access)?;
            if let Some(image)=slot.image{
                let valid=slot.states_match(key.required_state,|subresource|{
                    recorded_image_state(key.image_states,image.resource,image.resource_cookie,subresource)
                        .or_else(||key.public_image_states.then_some(key.required_state))
                });
                match valid{Ok(true)=>{},Ok(false)=>{native_descriptors::release_sampled_slot(slot);return Err(INVALID);},Err(e)=>{native_descriptors::release_sampled_slot(slot);return Err(e);}}
            }
            node.work.view_owner = slot.owner;
            node.work.bytes=if node.work.kind==17{slot.storage_binding_metadata()}else{slot.binding_metadata()};
            node.work.format=if node.work.kind==17{slot.image.map_or(0,|s|s.format)}else{0};node.work.mapping=if node.work.kind==17{u32::from(key.access)}else{0};
            node.sampled_slot = Some(slot);
            continue;
        }
        if matches!(node.work.kind,16|19|21|22){node.work.view_owner=key.array_element as usize;}
        let kind = if node.work.kind == 5 || node.work.kind==16 { 2 } else if matches!(node.work.kind,11|19) { 3 } else if matches!(node.work.kind,13|20|21|22) { 4 } else { node.work.kind };
        let slot = native_descriptors::retain_shader_slot(&key.heap, key.handle, key.offset, kind)?;
        let shape = slot.shape;
        let texel=node.work.parameter>=192 || (node.work.parameter>=64 && node.work.parameter<128 && matches!(node.work.kind,13|21));
        let view_matches = if key.shader_format != 0 {
            (if texel { crate::native_images::formats::buffer_srv_return_class(shape.format)==Some(key.shader_format) && (key.access&0x0400==0 || matches!(shape.format,42|43) && shape.format==u32::from(key.shader_format)) } else {shape.format == u32::from(key.shader_format)}) && shape.flags == 0 && shape.stride == 0
        } else if key.shader_stride == 0 {
            shape.format == 39 && shape.flags == 1 && shape.stride == 0
        } else {
            shape.format == 0 && shape.flags == 0 && shape.stride == u32::from(key.shader_stride)
        };
        if kind != 2 && (!view_matches ||
            (!texel && shape.resource != 0 && shape.bytes < u64::from(node.work.required_bytes))) {
            native_descriptors::release_shader_slot(slot);
            return Err(NO_INTERFACE);
        }
        if matches!(node.work.kind,20|22) {
            if slot.counter.resource==0{
                if node.work.kind==20{native_descriptors::release_shader_slot(slot);return Err(native_objects::DEVICE_REMOVED);}
                node.counter_fault=CounterFaultIdentity{device,cookie};node.work.kind=23;
                node.work.buffer_token=&node.counter_fault as *const CounterFaultIdentity as usize as u64;
                node.work.offset=0;node.work.bytes=8;node.slot=Some(slot);continue;
            }
            let range=match native_resources::retain_counter_view_range(device,cookie,slot.counter.resource,slot.counter.resource_cookie,slot.counter_buffer_offset){Ok(range)=>range,Err(status)=>{native_descriptors::release_shader_slot(slot);return Err(status);}};
            let state=recorded_buffer_state(key.states,range.resource,range.resource_cookie).unwrap_or(if range.kind==crate::resources::DEFAULT{key.required_state}else{range.initial});
            if !native_resources::counter_state_allows(range.kind,state){native_resources::release_buffer_range(range);native_descriptors::release_shader_slot(slot);return Err(INVALID);}
            let mut previous=bindings.head;let mut duplicate=false;
            while previous!=node as *mut CbvBindingNode as usize{
                assert!(previous!=0);let other=unsafe{&*(previous as *const CbvBindingNode)};
                if matches!(other.work.kind,20|22) && other.range.as_ref().is_some_and(|r|r.token==range.token && r.offset==range.offset){duplicate=true;break;}
                previous=other.next;
            }
            if duplicate{native_resources::release_buffer_range(range);native_descriptors::release_shader_slot(slot);return Err(INVALID);}
            node.work.buffer_token=range.token;node.work.offset=range.offset;node.work.bytes=4;node.range=Some(range);node.slot=Some(slot);continue;
        }
        let range = if shape.resource == 0 {
            None
        } else {
            let range = match native_resources::retain_buffer_view_range(
                device, cookie, shape.resource, shape.resource_cookie,
                slot.buffer_offset, shape.bytes,
            ) {
                Ok(v) => v,
                Err(e) => {
                    native_descriptors::release_shader_slot(slot);
                    return Err(e);
                }
            };
            // Descriptors may legally change after Close. Resolve current
            // contents now, but check the exact resource's state at this
            // particular consumed command, never a later transition or another
            // resource generation with the same caller storage address.
            let state=recorded_buffer_state(key.states,range.resource,range.resource_cookie).unwrap_or(if range.kind==crate::resources::DEFAULT{key.required_state}else{range.initial});
            if range.resource != shape.resource
                || range.resource_cookie != shape.resource_cookie
                || (kind == 4 && range.kind != crate::resources::DEFAULT)
                || !native_resources::buffer_state_allows(
                    range.kind,
                    state,
                    key.required_state,
                )
            {
                native_resources::release_buffer_range(range);
                native_descriptors::release_shader_slot(slot);
                return Err(NO_INTERFACE);
            }
            Some(range)
        };
        node.work.format=if texel{shape.format}else{0};
        node.work.mapping=if texel{if kind==4{u32::from(key.access&0x0700)}else{slot.mapping}}else{0};
        node.work.buffer_token = range.as_ref().map_or(0, |v| v.token);
        node.work.offset = range.as_ref().map_or(0, |v| v.offset);
        node.work.bytes = if matches!(node.work.kind,11|13|19|21) { range.as_ref().map_or(65536, |v| v.bytes) } else if kind == 2 { range.as_ref().map_or(0, |v| v.bytes) }
            else { range.as_ref().map_or(65536, |v| v.bytes.min(65536)) };
        node.range = range;
        node.slot = Some(slot);
    }
    assert!(next == 0);
    Ok(())
}
fn clear_table_chain(bindings: &mut CbvBindings) {
    let mut next = bindings.head;
    for _ in 0..bindings.count {
        let node = unsafe { &mut *(next as *mut CbvBindingNode) };
        next = node.next;
        if node.table.is_none() {
            continue;
        }
        if let Some(range) = node.range.take() {
            native_resources::release_buffer_range(range);
        }
        if let Some(slot) = node.sampled_slot.take() { native_descriptors::release_sampled_slot(slot); }
        node.work.view_owner = 0;
        if let Some(slot) = node.slot.take() {
            native_descriptors::release_shader_slot(slot);
        }
        if node.work.kind==23{node.work.kind=22;}node.counter_fault=CounterFaultIdentity::default();
        node.work.buffer_token = 0;
        node.work.offset = 0;
        node.work.bytes = 0;
    }
    assert!(next == 0);
}
fn recording_table_chains(
    owners: &mut RecordingOwners,
    mut operation: impl FnMut(&mut CbvBindings) -> Result<(), i32>,
) -> Result<(), i32> {
    let mut next = owners.graphics_stream.head;
    for _ in 0..owners.graphics_stream.count {
        let node = unsafe { &mut *(next as *mut GraphicsRecording) };
        next = node.next;
        operation(&mut node.cbvs)?;
    }
    assert!(next == 0);
    Ok(())
}
/// Queue Operating owns this pending payload exclusively. Concurrent origin
/// reset may detach its generation, but cannot take or mutate pending owners.
fn clear_attachment_submissions(owners:&mut RecordingOwners){
    let mut next=owners.graphics_stream.head;
    for _ in 0..owners.graphics_stream.count{let node=unsafe{&mut *(next as *mut GraphicsRecording)};next=node.next;
        for view in node.target.iter_mut().chain(node.extra_targets.iter_mut().flatten()).chain(node.depth.iter_mut()){native_descriptors::clear_rtv_submission(view);}
        if let Some(clear)=node.image_clear.as_mut(){native_descriptors::clear_image_clear_submission(clear);}
    }
    for view in owners.render_target.iter_mut().chain(owners.depth_target.iter_mut()){native_descriptors::clear_rtv_submission(view);}
    if let Some(clear)=owners.clear.as_mut(){native_descriptors::clear_rtv_submission(&mut clear.target);}
}
fn hydrate_pending_tables(index: usize,submission:&mut Submission) -> Result<(), i32> {
    let (device, cookie, pointer) = with_registry(|registry| {
        let queue = &mut registry.queues[index];
        assert!(queue.operating);
        let pending = queue
            .pending
            .as_mut()
            .expect("submission owns pending generation");
        (
            queue.device,
            queue.device_cookie,
            &mut pending.owners as *mut RecordingOwners as usize,
        )
    });
    let owners = unsafe { &mut *(pointer as *mut RecordingOwners) };
    let result = (||{
        let mut next=owners.graphics_stream.head;
        for _ in 0..owners.graphics_stream.count {
            let node=unsafe{&mut *(next as *mut GraphicsRecording)};next=node.next;
            for view in node.target.iter_mut().chain(node.extra_targets.iter_mut().flatten()).chain(node.depth.iter_mut()){native_descriptors::hydrate_rtv(view)?;}
            node.work.target=node.target.as_ref().map_or(0,|v|v.owner() as u64);
            node.work.depth_target=node.depth.as_ref().map_or(0,|v|v.owner() as u64);
            for i in 0..7{node.work.targets_tail[i]=node.extra_targets[i].as_ref().map_or(0,|v|v.owner() as u64);}
            if let Some(clear)=node.image_clear.as_mut(){native_descriptors::hydrate_image_clear(clear,device,cookie)?;node.work.image_clear.owner=clear.owner() as u64;}
            if let Some(read)=node.predicate_source.as_ref(){let (token,offset)=native_resources::resolve_indirect_read(read)?;node.work.copy.source=token;node.work.copy.source_offset=offset;}
            if let Some(indirect)=node.indirect.as_ref(){let (token,offset)=native_resources::resolve_indirect_read(&indirect.arguments)?;node.work.indirect.buffer_token=token;node.work.indirect.offset=offset;}
            for (i,capture) in node.stream_output.iter().enumerate(){if let Some(capture)=capture{
                let (token,offset)=native_resources::resolve_buffer_write(&capture.data)?;let (counter,counter_offset)=native_resources::resolve_buffer_write(&capture.counter)?;
                let work=&mut node.work.stream_output[i];work.buffer_token=token;work.offset=offset;work.counter_token=counter;work.counter_offset=counter_offset;
            }}
            if let Some(upload)=node.texture_upload.as_ref(){let (token,offset)=native_resources::resolve_upload(upload)?;node.work.texture.buffer=token;node.work.texture.footprint.offset=offset;}
            if let Some(writer)=node.destination_write.as_ref(){let (token,offset)=native_resources::resolve_buffer_write(writer)?;
                match node.work.kind{
                    QUERY_RESOLVE=>{node.work.query.buffer=token;node.work.query.offset=offset;},
                    BUFFER_UAV_CLEAR=>{node.work.fill.buffer=token;node.work.fill.offset=offset;},
                    TEXTURE_TRANSFER=>{node.work.texture.buffer=token;node.work.texture.footprint.offset=offset;},
                    _=>unreachable!("retained buffer writer belongs to query,clear or transfer work"),
                }
            }
            let mut vertex=node.vertices.head;
            for _ in 0..node.vertices.count{let view=unsafe{&mut *(vertex as *mut VertexBindingNode)};vertex=view.next;
                if let Some(range)=view.range.as_ref(){let (token,offset)=native_resources::resolve_buffer_range(range)?;view.work.buffer_token=token;view.work.offset=offset;}
            }
            if let Some(index)=node.index.as_ref(){let (token,offset)=native_resources::resolve_buffer_range(&index.range)?;node.work.indexed.buffer_token=token;node.work.indexed.offset=offset;}
            if node.image_state!=0 {
                let state=unsafe{&*(node.image_state as *const SampledStateRecording)};
                let image=native_images::resolve_image_token(&state.image)?;
                match node.work.kind {
                    TEXTURE_TRANSFER=>node.work.texture.image=image,
                    IMAGE_COPY|IMAGE_REGION_COPY|IMAGE_RESOLVE|IMAGE_BLIT=>{
                        let source=native_images::resolve_image_token(node.copy_source_image.as_ref().expect("image-pair work retains its source"))?;
                        match node.work.kind{
                            IMAGE_COPY=>{node.work.image_copy.source=source;node.work.image_copy.destination=image;},
                            IMAGE_REGION_COPY=>{node.work.image_region.source=source;node.work.image_region.destination=image;},
                            IMAGE_RESOLVE=>{node.work.image_resolve.source=source;node.work.image_resolve.destination=image;},
                            IMAGE_BLIT=>{node.work.image_blit.source=source;node.work.image_blit.destination=image;},
                            _=>unreachable!(),
                        }
                    },
                    _=>unreachable!("only image work carries a state owner"),
                }
            }
            if let Some(copy)=node.copy.as_ref(){
                let bound=native_resources::resolve_copy(copy)?;
                node.work.copy=BufferCopyWork{source:bound.source_token,destination:bound.destination_token,
                    source_offset:bound.source_offset,destination_offset:bound.destination_offset,bytes:bound.bytes,..BufferCopyWork::default()};
            }
        }
        assert!(next==0);
        if matches!(submission,Submission::RenderTarget{..}|Submission::Direct{..}){
            for view in owners.render_target.iter_mut().chain(owners.depth_target.iter_mut()){native_descriptors::hydrate_rtv(view)?;}
            if let Some(clear)=owners.clear.as_mut(){native_descriptors::hydrate_rtv(&mut clear.target)?;}
            match submission{
                Submission::RenderTarget{binding,clear,..}=>{*binding=owners.render_target.as_ref().map_or(0,RtvLease::owner);*clear=owners.clear.as_ref().map_or(0,|v|v.target.owner());},
                Submission::Direct{target,depth_target,indexed,..}=>{
                    *target=owners.render_target.as_ref().map(RtvLease::owner);*depth_target=owners.depth_target.as_ref().map_or(0,RtvLease::owner);
                    if let (Some(binding),Some(work))=(owners.index_binding.as_ref(),indexed.as_mut()){
                        let (token,offset)=native_resources::resolve_buffer_range(&binding.range)?;work.buffer_token=token;work.offset=offset;
                    }
                },
                _=>unreachable!(),
            }
        }
        recording_table_chains(owners, |chain| hydrate_table_chain(device, cookie, chain))
    })();
    if result.is_err() {
        recording_table_chains(owners, |chain| {
            clear_table_chain(chain);
            Ok(())
        })
        .expect("cleanup cannot fail");
        clear_attachment_submissions(owners);
    }
    if result==Err(native_objects::DEVICE_REMOVED){let _=native_objects::remove_device(device,cookie);}
    result
}
fn clear_finished_tables(index: usize, result: TransferResult, status: i32, attempted_call: bool) {
    if !valid_result(result) {
        return;
    }
    let pointer = with_registry(|registry| {
        let queue = &mut registry.queues[index];
        assert!(queue.operating);
        let pending = queue.pending.as_mut()?;
        let (accepted, value) = if attempted_call && result.attempted != 0 {
            (result.accepted == 1, result.submitted)
        } else {
            (pending.accepted, pending.value)
        };
        let complete = result.drain_complete != 0
            || (status >= 0 && accepted && value != 0 && result.completed >= value);
        (complete || (attempted_call && result.attempted == 0))
            .then_some(&mut pending.owners as *mut RecordingOwners as usize)
    });
    if let Some(pointer) = pointer {
        let owners = unsafe { &mut *(pointer as *mut RecordingOwners) };
        recording_table_chains(owners, |chain| {
            clear_table_chain(chain);
            Ok(())
        })
        .expect("cleanup cannot fail");
        clear_attachment_submissions(owners);
    }
}

// Active query links reuse their retained BeginQuery history nodes. Logical
// overlap has no fixed type/stream slot limit and needs no second allocation.
fn active_query_find(mut next: usize, mut matches: impl FnMut(QueryKey) -> bool) -> Option<usize> {
    while next != 0 {
        let node = unsafe { &*(next as *const GraphicsRecording) };
        let q = node.work.query;
        if matches(QueryKey { owner: q.owner as usize, index: q.index, kind: q.heap_kind, data_kind: q.data_kind }) {
            return Some(next);
        }
        next = node.active_query_next;
    }
    None
}

/// Genuine DIRECT queries and COMPUTE timestamps share the owned work history.
/// The C shim owns official types; every supplied key is checked against the
/// exact live device generation before immutable command ownership can commit.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_query_record(
    storage: usize,
    cookie: u64,
    heap: usize,
    heap_cookie: u64,
    operation: u32,
    data_kind: u32,
    index: u32,
    count: u32,
    destination: usize,
    destination_cookie: u64,
    offset: u64,
) -> i32 {
    // Queries do not select a graphics/compute root stage. Keep both binding
    // sets intact when timestamps bracket compute dispatches on a DIRECT list.
    let binding_kind = match with_registry(|registry| {
        let i = registry.list(storage, cookie)?;
        let list = &registry.lists[i];
        Some(if list.kind == Kind::Direct && list.root_stage != Kind::Compute { Kind::Direct } else if list.kind == Kind::Direct { Kind::Compute } else { list.kind })
    }) {
        Some(kind @ (Kind::Direct | Kind::Compute)) => kind,
        _ => return INVALID,
    };
    let (slot, device, device_cookie) = match binding_begin(storage, cookie, binding_kind) {
        Ok(v) => v,
        Err(s) => return s,
    };
    let snapshot = with_registry(|registry| {
        let list = &registry.lists[slot];
        if list.runtime_error == 0 {
            return Err(NO_INTERFACE);
        }
        if list.kind == Kind::Compute && data_kind != 2 {
            return Err(INVALID);
        }
        if list.graphics_stream.count == u32::MAX {
            return Err(NO_MEMORY);
        }
        Ok((
            list.active_queries,
            buffer_use_state_for(list,destination,destination_cookie,native_resources::COPY_DEST),
        ))
    });
    let (active, destination_state) = match snapshot {
        Ok(v) => v,
        Err(s) => {
            binding_failed(slot);
            return s;
        }
    };
    let query = match crate::native_queries::retain_query(device, device_cookie, heap, heap_cookie)
    {
        Ok(v) => v,
        Err(s) => {
            binding_failed(slot);
            return s;
        }
    };
    let mut candidate = GraphicsRecording {
        next: 0,active_query_next:0,
        pipeline: None,
        root: None,
        target: None,
        extra_targets: [const { None }; 7],
        depth: None,
        index: None,
        stream_output:[const{None};4],
        vertices: VertexBindings::new(),
        cbvs: CbvBindings::new(),
        query: Some(query),
        destination_write: None,
        image_clear:None,copy:None,texture_upload:None,image_state:0,copy_source_image:None,predicate_source:None,
        indirect: None,
        work: GraphicsWork::default(),
    };
    let prepared = (|| -> Result<(usize, bool), i32> {
        let q = candidate.query.as_ref().unwrap();
        let expected = match data_kind {
            0 | 1 => 0,
            2 => 1,
            3 => 2,
            4..=7 => 3,
            _ => return Err(NO_INTERFACE),
        };
        if q.kind != expected
            || index > q.count
            || count > q.count - index
            || !matches!(operation, QUERY_BEGIN | QUERY_END | QUERY_RESOLVE)
        {
            return Err(INVALID);
        }
        if operation != QUERY_RESOLVE
            && (count != 1 || destination != 0 || destination_cookie != 0 || offset != 0)
        {
            return Err(INVALID);
        }
        let key = QueryKey {
            owner: q.owner,
            index,
            kind: q.kind,
            data_kind,
        };
        let mut ended = 0;
        let kind = match operation {
            QUERY_BEGIN => {
                if q.kind == 1 {
                    return Err(INVALID);
                }
                if active_query_find(active, |live| live.owner == q.owner && live.index == index).is_some() {
                    return Err(INVALID);
                }
                QUERY_BEGIN
            }
            QUERY_END if q.kind == 1 => QUERY_TIMESTAMP,
            QUERY_END => {
                ended = active_query_find(active, |live| live == key).ok_or(INVALID)?;
                QUERY_END
            }
            QUERY_RESOLVE => {
                if active_query_find(active, |query|query.owner==q.owner&&query.index>=index&&query.index-index<count).is_some(){return Err(INVALID);}
                QUERY_RESOLVE
            }
            _ => return Err(INVALID),
        };
        candidate.work.kind = kind;
        candidate.work.query = QueryWork {
            owner: q.owner as u64,
            heap_kind: q.kind,
            heap_count: q.count,
            index,
            count,
            data_kind,
            ..QueryWork::default()
        };
        if kind == QUERY_RESOLVE {
            let bytes = u64::from(count)
                .checked_mul(if data_kind==3 {88}else if data_kind>=4 {16}else{8})
                .ok_or(INVALID)?;
            let writer = native_resources::retain_query_write(
                device,
                device_cookie,
                destination,
                destination_cookie,
                offset,
                bytes,
                destination_state,
            )?;
            if writer.adapter != q.adapter {
                native_resources::release_buffer_write(writer);
                return Err(INVALID);
            }
            candidate.work.query.buffer = writer.token;
            candidate.work.query.offset = writer.offset;
            candidate.work.query.bytes = bytes;
            candidate.destination_write = Some(writer);
        }
        Ok((ended, kind == QUERY_RESOLVE && count == 0))
    })();
    let (ended, no_work) = match prepared {
        Ok(v) => v,
        Err(s) => {
            release_graphics_recording(candidate);
            binding_failed(slot);
            return s;
        }
    };
    if no_work {
        release_graphics_recording(candidate);
        let admitted = native_objects::with_device_admission(device, device_cookie, || {
            let list = unsafe { &mut *REGISTRY.0.get() }
                .lists
                .get_mut(slot)
                .unwrap();
            assert!(list.operating && list.cookie == cookie && list.phase == Phase::Recording);
            list.operating = false;
            Ok(())
        });
        return admitted.map_or_else(
            |s| {
                binding_failed(slot);
                s
            },
            |()| 0,
        );
    }
    let memory =
        unsafe { ql_dx12_native_recording_allocate(core::mem::size_of::<GraphicsRecording>()) }
            as *mut GraphicsRecording;
    if memory.is_null() {
        release_graphics_recording(candidate);
        binding_failed(slot);
        return NO_MEMORY;
    }
    unsafe {
        memory.write(candidate);
    }
    let committed = native_objects::with_device_admission(device, device_cookie, || {
        let list = &mut unsafe { &mut *REGISTRY.0.get() }.lists[slot];
        assert!(list.operating && list.cookie == cookie && list.phase == Phase::Recording);
        list.graphics_stream.append(memory as usize);
        if operation == QUERY_BEGIN {
            unsafe { (*memory).active_query_next = list.active_queries; }
            list.active_queries = memory as usize;
        } else if ended != 0 {
            let mut link = &mut list.active_queries as *mut usize;
            unsafe {
                while *link != ended {
                    link = &mut (*(*link as *mut GraphicsRecording)).active_query_next;
                }
                *link = (*(ended as *const GraphicsRecording)).active_query_next;
            }
        }
        if list.kind == Kind::Direct {
            list.direct_mode = DirectMode::Draw;
        }
        list.dispatched = true;
        list.operating = false;
        Ok(())
    });
    match committed {
        Ok(()) => 0,
        Err(s) => {
            release_graphics_recording(unsafe { memory.read() });
            unsafe { ql_dx12_native_recording_free(memory.cast()) };
            binding_failed(slot);
            s
        }
    }
}

/// Genuine original R0 ExecuteIndirect records opaque GPU argument reads. The
/// graphics path is rootless indexed/non-indexed graphics with no count buffer.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_execute_indirect_record(
    storage: usize,
    cookie: u64,
    signature: usize,
    signature_cookie: u64,
    count: u32,
    buffer: usize,
    buffer_cookie: u64,
    offset: u64,
    count_buffer: usize,
    count_cookie: u64,
    count_offset: u64,
) -> i32 {
    let request=IndirectRequest{signature,signature_cookie,buffer,buffer_cookie,offset,count,count_buffer,count_cookie,count_offset};
    let device=with_registry(|r|r.list(storage,cookie).map(|i|(r.lists[i].device,r.lists[i].device_cookie)));
    let Some((device,device_cookie))=device else{return INVALID;};
    let signature_owner=match native_signatures::retain_signature(device,device_cookie,signature,signature_cookie){Ok(v)=>v,Err(e)=>return e};
    let compute=signature_owner.kind==2;native_signatures::release_signature(signature_owner);
    if compute{record_compute_dispatch(storage,cookie,0,0,0,Some(request))}
    else{record_graphics_command(storage,cookie,DrawArguments::default(),None,Some(request))}
}

/// Single-word buffer UAV clears are fixed-function fills. Snapshot the non-shader-visible CPU
/// descriptor, then retain only the independently owned destination interval.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_clear_image_uav(storage:usize,cookie:u64,gpu:u64,cpu:usize,resource:usize,resource_cookie:u64,values:*const u32,float_clear:u32,rectangle_count:u32,rectangles:*const ClearRect)->i32{
    if values.is_null() || float_clear>1 || rectangle_count>CLEAR_RECT_LIMIT || (rectangle_count!=0 && rectangles.is_null()){return INVALID;}let mut values=unsafe{[values.read_unaligned(),values.add(1).read_unaligned(),values.add(2).read_unaligned(),values.add(3).read_unaligned()]};
    let kind=match with_registry(|r|{let i=r.list(storage,cookie).ok_or(INVALID)?;match r.lists[i].kind{Kind::Direct=>Ok(Kind::Direct),Kind::Compute=>Ok(Kind::Compute),_=>Err(NO_INTERFACE)}}){Ok(v)=>v,Err(e)=>return e};
    let (slot,device,device_cookie)=match binding_begin(storage,cookie,kind){Ok(v)=>v,Err(e)=>return e};
    let identity=with_registry(|r|{let list=&r.lists[slot];
        if list.runtime_error==0 || (kind==Kind::Direct && list.direct_mode!=DirectMode::Draw){return Err(NO_INTERFACE);}
        if list.graphics_stream.count==u32::MAX{return Err(NO_MEMORY);}Ok(list.shader_heaps[native_descriptors::HEAP_TYPE_RESOURCE as usize].as_ref().ok_or(INVALID)?.identity())
    });
    let clear=identity.and_then(|identity|{let heap=native_descriptors::retain_shader_heap_identity(identity)?;let clear=native_descriptors::retain_image_clear_view(&heap,gpu,cpu,resource,resource_cookie,float_clear!=0);native_descriptors::release_shader_heap(heap);clear});
    let clear=match clear{Ok(v)=>v,Err(e)=>{binding_failed(slot);return e;}};
    let shape=clear.shape();let mut float_clear=float_clear;
    // Uint clears preserve the low component bits, unlike floating RTV clears.
    // Sign-extend narrow SINT values so Vulkan receives representable integers.
    if clear.uint_reinterpret(){
        values=native_images::formats::image_clear_uint_pattern(shape.format,values).expect("admitted bit-precise image clear");
    }else if float_clear==0 && shape.format==65 {
        // A8 has its own Vulkan compatibility class; an R8_UINT view is invalid.
        // Every UNORM8 code round-trips exactly through a normalized alpha clear.
        values=[0,0,0,((values[3]&255) as f32/255.0).to_bits()];float_clear=1;
    }else if float_clear==0 {
        let format=native_images::formats::color_format(shape.format).expect("admitted typed clear");
        for (channel,value) in values.iter_mut().enumerate() {
            let bits=if format.bits==10 && channel==3 {2}else{format.bits};
            if bits<32 {
                *value &= (1u32<<bits)-1;
                if format.scalar==2 { *value=((*value<<(32-bits)) as i32>>(32-bits)) as u32; }
            }
        }
    }else if let Some(converted)=native_images::formats::image_float_clear_values(shape.format,values){
        values=converted;
    }

    let mut staged=GraphicsStream::new();
    let mut current=Some(clear);
    let recorded=(|| -> Result<(),i32>{
        while let Some(clear)=current.take(){
            current=match native_descriptors::retain_image_clear_next(&clear,device,device_cookie){
                Ok(next)=>next,Err(e)=>{native_descriptors::release_image_clear(clear);return Err(e);}
            };
            let command=match image_clear_window_command(clear,slot,device,device_cookie,resource,resource_cookie,values,float_clear,rectangle_count,rectangles){
                Ok(command)=>command,Err((clear,e))=>{native_descriptors::release_image_clear(clear);return Err(e);}
            };
            let memory=unsafe{ql_dx12_native_recording_allocate(core::mem::size_of::<GraphicsRecording>())} as *mut GraphicsRecording;
            if memory.is_null(){release_graphics_recording(command);return Err(NO_MEMORY);}
            unsafe{memory.write(command);}staged.append(memory as usize);
        }
        Ok(())
    })();
    if let Err(e)=recorded{
        if let Some(clear)=current{native_descriptors::release_image_clear(clear);}
        release_graphics_stream(staged);binding_failed(slot);return e;
    }
    let result=native_objects::with_device_admission(device,device_cookie,||{
        let list=unsafe{&mut (*REGISTRY.0.get()).lists[slot]};
        append_clear_commands(&mut list.graphics_stream,&staged)?;
        list.dispatched=true;list.operating=false;Ok(())
    });
    match result{Ok(())=>0,Err(e)=>{release_graphics_stream(staged);binding_failed(slot);e}}
}

fn image_clear_window_command(clear:native_descriptors::ImageClearLease,slot:usize,device:usize,device_cookie:u64,resource:usize,resource_cookie:u64,values:[u32;4],float_clear:u32,rectangle_count:u32,rectangles:*const ClearRect)->Result<GraphicsRecording,(native_descriptors::ImageClearLease,i32)>{
    let shape=clear.shape();
    let validated=native_objects::with_device_admission(device,device_cookie,||{
        let list=unsafe{&(*REGISTRY.0.get()).lists[slot]};let first=if shape.dimension==native_descriptors::VIEW_TEXTURE3D{0}else{shape.first_layer};let layers=if shape.dimension==native_descriptors::VIEW_TEXTURE3D{1}else{shape.layers};
        for layer in first..first+layers{let sub=layer*clear.image().mip_levels()+shape.base_mip;if image_use_state_at(list,clear.image(),resource,resource_cookie,sub,native_resources::UNORDERED_ACCESS)!=native_resources::UNORDERED_ACCESS{return Err(INVALID);}}Ok(())
    });
    if let Err(e)=validated{return Err((clear,e));}
    let mut regions=RenderTargetWork::default();
    let predicate=with_registry(|r|r.lists[slot].graphics_stream.predicate!=0);
    let extent=clear.image().extent();let extent=((extent.0>>shape.base_mip).max(1),(extent.1>>shape.base_mip).max(1));
    if rectangle_count==0 && (clear.uint_reinterpret() || predicate || (shape.dimension==native_descriptors::VIEW_TEXTURE3D && (shape.first_layer!=0 || shape.layers!=clear.image().view_slices_at(shape.base_mip)))) {
        regions.flags=RENDER_TARGET_CLEAR|RENDER_TARGET_CLEAR_RECTS;regions.rect_count=1;
        regions.rectangles[0]=ClearRect{left:0,top:0,right:extent.0 as i32,bottom:extent.1 as i32};
    }
    if rectangle_count!=0 {
        regions.flags=RENDER_TARGET_CLEAR|RENDER_TARGET_CLEAR_RECTS;
        for i in 0..rectangle_count as usize{if let Some(rect)=unsafe{rectangles.add(i).read_unaligned()}.clipped(extent){regions.rectangles[regions.rect_count as usize]=rect;regions.rect_count+=1;}}
    }
    let work=GraphicsWork{kind:IMAGE_UAV_CLEAR,image_clear:ImageClearWork{owner:clear.owner() as u64,r:values[0],g:values[1],b:values[2],a:values[3],float_clear,reserved:0},attachment_clear:regions,..GraphicsWork::default()};
    Ok(GraphicsRecording{next:0,active_query_next:0,pipeline:None,root:None,target:None,extra_targets:[const{None};7],depth:None,index:None,work,query:None,destination_write:None,image_clear:Some(clear),copy:None,texture_upload:None,image_state:0,copy_source_image:None,predicate_source:None,indirect:None,stream_output:[const{None};4],vertices:VertexBindings::new(),cbvs:CbvBindings::new()})
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_clear_buffer_uav(
    storage: usize,
    cookie: u64,
    gpu: u64,
    cpu: usize,
    resource: usize,
    resource_cookie: u64,
    value: u32,
    float_clear: u32,
) -> i32 {
    unsafe{clear_buffer_uav(storage,cookie,gpu,cpu,resource,resource_cookie,[value;4],float_clear,0,core::ptr::null())}
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_clear_buffer_uav_rectangles(storage:usize,cookie:u64,gpu:u64,cpu:usize,resource:usize,resource_cookie:u64,value:u32,float_clear:u32,count:u32,rectangles:*const ClearRect)->i32 {
    if count!=0 && rectangles.is_null(){return INVALID;}
    unsafe{clear_buffer_uav(storage,cookie,gpu,cpu,resource,resource_cookie,[value;4],float_clear,count,rectangles)}
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_clear_buffer_uav_values(storage:usize,cookie:u64,gpu:u64,cpu:usize,resource:usize,resource_cookie:u64,values:*const u32,float_clear:u32,count:u32,rectangles:*const ClearRect)->i32{
 if values.is_null() || float_clear>1 || (count!=0 && rectangles.is_null()){return INVALID;}
 let copied=unsafe{values.cast::<[u32;4]>().read_unaligned()};
 unsafe{clear_buffer_uav(storage,cookie,gpu,cpu,resource,resource_cookie,copied,float_clear,count,rectangles)}
}
fn buffer_clear_span(offset:u64,bytes:u64,stride:u32,rect:ClearRect)->Option<(u64,u64)>{
    if stride==0 || rect.top>=1 || rect.bottom<=0 || rect.left>=rect.right{return None;}
    let elements=bytes/u64::from(stride);let first=(rect.left.max(0) as u64).min(elements);let end=(rect.right.max(0) as u64).min(elements);
    if first>=end{return None;}
    Some((offset.checked_add(first.checked_mul(u64::from(stride))?)?,(end-first).checked_mul(u64::from(stride))?))
}

// Staged clear nodes contain actions only. They all consume the predicate
// selected before this call, including when multiple clipped spans are emitted.
fn append_clear_commands(stream:&mut GraphicsStream,staged:&GraphicsStream)->Result<(),i32>{
    let count=stream.count.checked_add(staged.count).ok_or(NO_MEMORY)?;
    if staged.count==0{return Ok(());}
    let mut node=staged.head;while node!=0{let entry=unsafe{&mut *(node as *mut GraphicsRecording)};entry.work.predicate=stream.predicate as u64;node=entry.next;}
    if stream.tail==0{stream.head=staged.head;}else{unsafe{(*(stream.tail as *mut GraphicsRecording)).next=staged.head;}}
    stream.tail=staged.tail;stream.count=count;Ok(())
}

unsafe fn clear_buffer_uav(storage:usize,cookie:u64,gpu:u64,cpu:usize,resource:usize,resource_cookie:u64,values:[u32;4],float_clear:u32,count:u32,rectangles:*const ClearRect)->i32 {
    let kind = match with_registry(|r| {
        let i = r.list(storage, cookie).ok_or(INVALID)?;
        match r.lists[i].kind {
            Kind::Direct => Ok(Kind::Direct),
            Kind::Compute => Ok(Kind::Compute),
            _ => Err(NO_INTERFACE),
        }
    }) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let (slot, device, device_cookie) = match binding_begin(storage, cookie, kind) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let snapshot = with_registry(|r| {
        let list = &r.lists[slot];
        if list.runtime_error == 0
            || (kind == Kind::Direct && list.direct_mode != DirectMode::Draw)
        {
            return Err(NO_INTERFACE);
        }
        if list.graphics_stream.count == u32::MAX {
            return Err(NO_MEMORY);
        }
        Ok((
            list.shader_heaps[native_descriptors::HEAP_TYPE_RESOURCE as usize].as_ref().ok_or(INVALID)?.identity(),
            buffer_use_state_for(list,resource,resource_cookie,native_resources::UNORDERED_ACCESS),
        ))
    });
    let (heap, state) = match snapshot {
        Ok(v) => v,
        Err(e) => {
            binding_failed(slot);
            return e;
        }
    };
    let writer = (|| -> Result<(native_resources::BufferWriteLease,u64,u32,u32,[u32;4]), i32> {
        let heap = native_descriptors::retain_shader_heap_identity(heap)?;
        let view =
            native_descriptors::retain_buffer_clear_view(&heap, gpu, cpu, resource, resource_cookie, float_clear != 0);
        native_descriptors::release_shader_heap(heap);
        let view = view?;
        let writer = native_resources::retain_uav_clear_write(
            device,
            device_cookie,
            resource,
            resource_cookie,
            view.shape.offset,
            view.shape.bytes,
            state,
        );
        let shape=view.shape;
        native_descriptors::release_shader_slot(view);
        let texel=native_images::formats::buffer_texel_bytes(shape.format).unwrap_or(4);
        let pattern=if float_clear!=0{native_images::formats::buffer_clear_float_pattern(shape.format,values).expect("admitted FLOAT clear layout")}else{native_images::formats::buffer_clear_uint_pattern(shape.format,values).unwrap_or([values[0],0,0,0])};
        writer.map(|writer|(writer,shape.offset,shape.stride.max(texel),if texel!=4{texel}else{0},pattern))
    })();
    let (writer,logical_offset,stride,pattern_bytes,pattern) = match writer {Ok(v)=>v,Err(e)=>{binding_failed(slot);return e;}};
    let original=(logical_offset,writer.bytes);let mut first_writer=Some(writer);let mut staged=GraphicsStream::new();
    let recorded=(|| -> Result<(),i32>{
        for i in 0..count.max(1){
            let span=if count==0{Some(original)}else{buffer_clear_span(original.0,original.1,stride,unsafe{rectangles.add(i as usize).read_unaligned()})};
            let Some((offset,bytes))=span else{continue;};
            let writer=if let Some(mut writer)=first_writer.take(){writer.select_span(offset-original.0,bytes);writer}else{native_resources::retain_uav_clear_write(device,device_cookie,resource,resource_cookie,offset,bytes,state)?};
            let candidate=buffer_clear_command(writer,pattern,pattern_bytes);
            let memory=unsafe{ql_dx12_native_recording_allocate(core::mem::size_of::<GraphicsRecording>())} as *mut GraphicsRecording;
            if memory.is_null(){release_graphics_recording(candidate);return Err(NO_MEMORY);}
            unsafe{memory.write(candidate);}staged.append(memory as usize);
        }Ok(())
    })();
    if let Some(writer)=first_writer{native_resources::release_buffer_write(writer);}
    if let Err(e)=recorded{release_graphics_stream(staged);binding_failed(slot);return e;}
    let committed=native_objects::with_device_admission(device,device_cookie,||{
        let list=&mut unsafe{&mut *REGISTRY.0.get()}.lists[slot];
        assert!(list.operating && list.cookie==cookie && list.phase==Phase::Recording);
        append_clear_commands(&mut list.graphics_stream,&staged)?;
        list.dispatched|=staged.count!=0;
        list.operating=false;Ok(())
    });
    match committed{Ok(())=>0,Err(e)=>{release_graphics_stream(staged);binding_failed(slot);e}}
}

fn buffer_clear_command(writer:native_resources::BufferWriteLease,values:[u32;4],pattern_bytes:u32)->GraphicsRecording {
    let work = GraphicsWork {
        kind: BUFFER_UAV_CLEAR,
        fill: BufferFillWork {
            buffer: writer.token,
            offset: writer.offset,
            bytes: writer.bytes,
            value:values[0],
            reserved:pattern_bytes,
            value_y:if pattern_bytes>=8{values[1]}else{0},
            value_z:if pattern_bytes==16{values[2]}else{0},
            value_w:if pattern_bytes==16{values[3]}else{0},
        },
        ..GraphicsWork::default()
    };
    GraphicsRecording {
        next: 0,active_query_next:0,
        pipeline: None,
        root: None,
        target: None,
        extra_targets: [const { None }; 7],
        depth: None,
        index: None,
        work,
        query: None,
        destination_write: Some(writer),
        image_clear:None,copy:None,texture_upload:None,image_state:0,copy_source_image:None,predicate_source:None,
        indirect: None,
        stream_output:[const{None};4],
        vertices: VertexBindings::new(),
        cbvs: CbvBindings::new(),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_direct_set_stream_output(storage:usize,cookie:u64,start:u32,count:u32,views:*const StreamOutputView)->i32{
 if start>4 || count>4-start{return INVALID;}
 let (slot,device,device_cookie)=match binding_begin(storage,cookie,Kind::Direct){Ok(v)=>v,Err(e)=>return e};
 let mut copied=[StreamOutputView::default();4];
 for i in 0..count as usize {if !views.is_null(){copied[i]=unsafe{views.add(i).read_unaligned()};}
  let v=copied[i];if v.address==0 {copied[i]=StreamOutputView::default();}else if v.address%4!=0 || v.bytes==0 || v.bytes>u32::MAX as u64 || v.counter==0 || v.counter%4!=0{binding_failed(slot);return INVALID;}}
 let result=native_objects::with_device_admission(device,device_cookie,||{let list=unsafe{&mut (*REGISTRY.0.get()).lists[slot]};
  if list.runtime_error==0 || list.direct_mode!=DirectMode::Draw{return Err(NO_INTERFACE);}
  list.so_views[start as usize..(start+count) as usize].copy_from_slice(&copied[..count as usize]);list.operating=false;Ok(())});
 match result{Ok(())=>0,Err(e)=>{binding_failed(slot);e}}
}

unsafe extern "C"{fn ql_dx12_vk_graphics_capture_mask(owner:usize)->u32;}

#[cfg(test)]
#[path="native_predication_tests.rs"]
mod predication_tests;

#[cfg(test)]
#[path="native_bc_texture_tests.rs"]
mod bc_texture_tests;

#[cfg(test)]
#[path="native_present_tests.rs"]
mod present_tests;

#[cfg(test)]
mod buffer_clear_rectangle_tests {
    use super::{buffer_clear_span,ClearRect};
    #[test]fn clips_view_relative_elements_and_preserves_structured_stride(){assert_eq!(buffer_clear_span(120,24,12,ClearRect{left:1,top:-2,right:99,bottom:3}),Some((132,12)));assert_eq!(buffer_clear_span(16,68,4,ClearRect{left:-4,top:0,right:2,bottom:1}),Some((16,8)));assert_eq!(buffer_clear_span(16,68,4,ClearRect{left:16,top:0,right:99,bottom:1}),Some((80,4)));}
    #[test]fn empty_or_outside_rectangles_never_become_whole_view_clears(){for rect in [ClearRect{left:0,top:1,right:5,bottom:2},ClearRect{left:0,top:-2,right:5,bottom:0},ClearRect{left:3,top:0,right:3,bottom:1},ClearRect{left:9,top:0,right:2,bottom:1},ClearRect{left:-4,top:0,right:-1,bottom:1},ClearRect{left:8,top:0,right:9,bottom:1}]{assert_eq!(buffer_clear_span(16,16,4,rect),None);}}
}

#[cfg(test)]
mod rgb32_footprint_tests{
 use super::*;
 #[test]fn rgb32_rows_keep12_byte_texels_and_dword_placed_offsets(){
  let f=ImageReadbackFootprint{offset:512,row_pitch:256,slice_pitch:512,width:7,height:2,depth:2,format:6,..ImageReadbackFootprint::default()};
  assert_eq!(f.region_byte_extent(),Some(852));assert_eq!(f.byte_extent(),Some(852));
  assert!(ImageReadbackFootprint{offset:514,..f}.region_byte_extent().is_none());
  assert!(ImageReadbackFootprint{width:22,..f}.region_byte_extent().is_none());
 }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_counter_access_fault(context:usize){
    if context==0{return;}
    let identity=unsafe{&*(context as *const CounterFaultIdentity)};
    let _=native_objects::remove_device(identity.device,identity.cookie);
}

/// Pin the runtime's DIRECT presentation list while the paired adapter performs
/// a flip or composition handoff; the ordinary list owns any added GPU work.
pub fn primary_present_list_begin(list:usize,cookie:u64)->Result<(usize,u64),i32>{
    with_registry(|r|{
        let index=r.list(list,cookie).ok_or(INVALID)?;let l=&mut r.lists[index];
        if l.operating{return Err(BUSY);}
        if l.kind!=Kind::Direct || l.bundle || l.phase!=Phase::Recording{return Err(INVALID);}
        l.operating=true;Ok((l.device,l.device_cookie))
    })
}
pub fn primary_present_list_end(list:usize,cookie:u64){
    with_registry(|r|{let index=r.list(list,cookie).expect("present pins list");r.lists[index].operating=false;});
}
pub fn primary_present_context(identity:FenceQueueIdentity)->Result<usize,i32>{
    let owner=with_registry(|r|{
        let i=r.queue(identity.storage,identity.cookie).expect("present pins queue");
        assert!(r.queues[i].operating);r.queues[i].wddm_owner
    });
    unsafe extern "C"{fn ql_dx12_wddm_present_context(owner:usize,context:*mut usize)->i32;}
    let mut context=0;let status=unsafe{ql_dx12_wddm_present_context(owner,&mut context)};
    if status<0{Err(status)}else{Ok(context)}
}

#[repr(C)]
#[derive(Clone,Copy)]
pub struct PresentInput {
    pub source:usize,pub source_cookie:u64,pub destination:usize,pub destination_cookie:u64,
    pub source_subresource:u32,pub destination_subresource:u32,pub rect_count:u32,pub reserved:u32,pub rects:usize,
}
#[repr(C)]
#[derive(Clone,Copy,Default)]
pub struct PresentPacket {
    pub magic:u64,pub version:u32,pub bytes:u32,pub source_blob:u32,pub destination_blob:u32,
    pub source_subresource:u32,pub destination_subresource:u32,
}
#[repr(C)]
#[derive(Default)]
pub struct PresentOutput {
    pub source_allocation:u32,pub destination_allocation:u32,pub context:usize,
    pub added_work:u32,pub reserved:u32,pub packet:PresentPacket,
}
pub fn present_image_state(storage:usize,cookie:u64,image:&ImageLease,resource:usize,generation:u64,subresource:u32)->Result<(),i32>{
    if subresource>=image.subresource_count(){return Err(INVALID);}
    with_registry(|r|{
        let index=r.list(storage,cookie).ok_or(INVALID)?;let l=&r.lists[index];
        if image_use_state_at(l,image,resource,generation,subresource,0)!=0{return Err(INVALID);}Ok(())
    })
}
pub fn present_added_work(storage:usize,cookie:u64)->u32{
    with_registry(|r|{let l=&r.lists[r.list(storage,cookie).expect("present pins list")];
        u32::from(l.graphics_stream.count!=0 || l.dispatched || l.copy.is_some() || l.clear.is_some() || l.image_transition.is_some() || l.image_copy_recorded || l.resolve.is_some())})
}
fn clip_present_dirty_rect(rect:[i32;4],dst_extent:(u32,u32))->Option<[u32;4]>{
    let left=rect[0].max(0) as u32;
    let top=rect[1].max(0) as u32;
    let right=(rect[2].max(0) as u32).min(dst_extent.0);
    let bottom=(rect[3].max(0) as u32).min(dst_extent.1);
    (left<right && top<bottom).then_some([left,top,right,bottom])
}
fn build_present_blit_input(source_subresource:u32,destination_subresource:u32,a:(u32,u32,u32),b:(u32,u32,u32),src_samples:u32,src_format:u32,dst_format:u32,dirty_rect:Option<[i32;4]>)->Result<Option<ImageBlitInput>,i32>{
    let mut v=ImageBlitInput{source_subresource:source_subresource as u64,destination_subresource:destination_subresource as u64,
        source_right:a.0,source_bottom:a.1,destination_right:b.0,destination_bottom:b.1,
        flags:u32::from(src_samples>1)|(u32::from(src_format!=dst_format)<<1)|4|8,rotation:1,..ImageBlitInput::default()};
    if let Some(rect)=dirty_rect {
        let Some([left,top,right,bottom])=clip_present_dirty_rect(rect,(b.0,b.1)) else {return Ok(None);};
        // Keep the full viewport/source transform. Scissor alone selects the
        // dirty destination pixels, including fractional scaled source positions.
        v.clip_left=left;v.clip_top=top;v.clip_right=right;v.clip_bottom=bottom;
    }
    if !v.valid_bounds(a,b){return Err(INVALID);}Ok(Some(v))
}
fn present_blit_input(input:&PresentInput,src:&ImageLease,dst:&ImageLease,index:u32)->Result<Option<ImageBlitInput>,i32>{
    let a=src.subresource_extent(input.source_subresource as u64).ok_or(INVALID)?;
    let b=dst.subresource_extent(input.destination_subresource as u64).ok_or(INVALID)?;
    let dirty_rect=if input.rect_count!=0 {
        if input.rects==0{return Err(INVALID);}
        Some(unsafe{*((input.rects as *const [i32;4]).add(index as usize))})
    }else{None};
    build_present_blit_input(input.source_subresource,input.destination_subresource,a,b,src.sample_count(),src.format(),dst.format(),dirty_rect)
}
/// Record into the runtime-provided list once, before any potentially retried
/// queue handoff. Ordinary recording/pending owners retain every selected image.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_present_compose(storage:usize,cookie:u64,input:*const PresentInput)->i32{
    if input.is_null(){return INVALID;}let input=unsafe{*input};
    if input.destination==0 || input.reserved!=0{return INVALID;}
    let device=match primary_present_list_begin(storage,cookie){Ok(d)=>d,Err(e)=>return e};
    let images=(||{
        let src=native_images::retain_initialized_image(device.0,device.1,input.source,input.source_cookie)?;
        let dst=match native_images::retain_initialized_image(device.0,device.1,input.destination,input.destination_cookie){Ok(d)=>d,Err(e)=>{native_images::release_initialized_image(src);return Err(e);}};
        Ok((src,dst))
    })();
    primary_present_list_end(storage,cookie);
    let(src,dst)=match images{Ok(v)=>v,Err(e)=>return e};
    let result=(||{
        // Validate all rectangles before appending any work.
        let count=input.rect_count.max(1);
        for i in 0..count{let _=present_blit_input(&input,&src,&dst,i)?;}
        for i in 0..count {
            if let Some(value)=present_blit_input(&input,&src,&dst,i)? {
                let status=record_image_blit(storage,cookie,input.source,input.source_cookie,input.destination,input.destination_cookie,value,true);
                if status<0{return Err(status);}
            }
        }Ok(())
    })();
    native_images::release_initialized_image(src);native_images::release_initialized_image(dst);
    match result{Ok(())=>0,Err(e)=>e}
}
