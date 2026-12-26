//! Module: lightning.direct3d12_umd.native_descriptors
//! Purpose: Own bounded attachment/buffer/sampler heaps and actual native views.
//! Created: 2026-10-25
//! Architecture: C snapshots original R0 WDK descriptors and allocates raw CPU
//! arena bytes. Rust owns checked ranges, typed image leases and transactional
//! replacement. Vulkan view/sampler construction and cleanup occur outside policy locks.
use crate::native_images::{self, ImageLease};
use crate::native_objects::{self, KIND_DESCRIPTOR_HEAP, STORAGE_BYTES};
use crate::native_resources::{self, DescriptorBufferLease};
use core::cell::UnsafeCell;
use crate::native_objects::slots::Slots;

// Internal sampler packet: comparison nibble,anisotropy,ready flag,float bias.
fn sampler_binding_metadata(comparison:u32,max_anisotropy:u32,lod_bias:u32)->u64{
    (1u64<<31)|u64::from(comparison)|(u64::from(max_anisotropy)<<4)|(u64::from(lod_bias)<<32)
}
pub const BUNDLE_VERSION: u32 = 1;
pub const INFO_VERSION: u32 = 1;
pub const HEAP_TYPE_RESOURCE: u32 = 0;
pub const HEAP_TYPE_SAMPLER: u32 = 1;
pub const HEAP_SHADER_VISIBLE: u32 = 2;
pub const HEAP_TYPE_RTV: u32 = 2;
pub const HEAP_TYPE_DSV: u32 = 3;
pub const READ_ONLY_DEPTH: u32 = 1;
pub const READ_ONLY_STENCIL: u32 = 2;
pub const HEAP_CPU_VISIBLE: u32 = 1;
pub const SINGLE_NODE_MASK: u32 = 1;
pub const MAX_DESCRIPTORS: u32 = 16;
pub const MAX_HEAPS: usize = 16;
pub const DESCRIPTOR_BYTES: u32 = core::mem::size_of::<u64>() as u32;
pub const VIEW_TEXTURE1D: u32 = 2;
pub const VIEW_TEXTURE2D: u32 = 3;
pub const VIEW_TEXTURE3D: u32 = 4;
pub const VIEW_TEXTURECUBE:u32=5;
pub const DEFAULT_COMPONENT_MAPPING:u32=0x1688;
pub fn valid_component_mapping(mapping:u32)->bool {
    mapping & !0x1fff==0 && mapping & 0x1000!=0 &&
        (0..4).all(|component|(mapping>>(component*3))&7<=5)
}
/// Ones in an empty read after the SRV's component mapping. Present format
/// channels return zero; absent alpha and forced-one selectors return one.
fn sampled_out_of_bounds_ones(format:u32,mapping:u32)->u32 {
    let alpha_missing=native_images::formats::texture_color_format(format).is_some_and(|f|f.channels<4 && format!=65)
        || matches!(format,21|22|46|47|80|81|83|84|95|96);
    let mut ones=0;
    for lane in 0..4 {let source=(mapping>>(lane*3))&7;if source==5 || source==3&&alpha_missing {ones|=1<<lane;}}
    ones
}
/// Query facts occupy the unused bits around the existing empty/default bits.
/// The ready bit distinguishes these facts from older private metadata packets.
fn image_query_metadata(width:u32,height:u32,depth:u32,layers:u32,mips:u32,samples:u32)->Option<u64>{
    if !(1..=16384).contains(&width) || !(1..=16384).contains(&height)
        || !(1..=2048).contains(&depth) || !(1..=2048).contains(&layers)
        || !(1..=15).contains(&mips) || !samples.is_power_of_two() || samples>64{return None;}
    Some((1u64<<63)|(u64::from(width-1)<<1)|(u64::from(height-1)<<15)
        |(u64::from(samples.trailing_zeros())<<29)|(u64::from(depth-1)<<36)
        |(u64::from(layers-1)<<47)|(u64::from(mips-1)<<58))
}
// Non-volume depth views have no depth extent. Reuse its low two bits for
// comparison reference precision: 0=float32,1=UNORM16,2=UNORM24. Volume
// query/LOD metadata retains the original full depth extent unchanged.
fn comparison_view_format(format:u32)->bool{matches!(format,21|41|46|56)}
const COMPARISON_COPY_VIEW:u32=512;
fn sampled_reference_metadata(format:u32,dimension:u32)->u64{
    if dimension==VIEW_TEXTURE3D{return 0;}
    u64::from(match format{56=>1u32,46=>2,_=>0})<<36
}
fn empty_sampled_mips(shape:SampledImageShape,bits:u32)->bool{
    f32::from_bits(bits)>(shape.base_mip+shape.mip_levels-1)as f32
}
/// D3D mip selection permits eight fractional bits. Keep the clamp in
/// resource mip coordinates; never change the view's base dimensions.
pub fn normalized_min_lod(bits:u32)->Option<u32>{
    let value=f32::from_bits(bits);
    if !value.is_finite() || value<0.0{return None;}
    let value=if value>=65536.0{value}else{((value*256.0+0.5) as u32) as f32/256.0};
    Some(value.to_bits())
}
const INVALID: i32 = 0x8007_0057u32 as i32;
const NO_MEMORY: i32 = 0x8007_000Eu32 as i32;
const BUSY: i32 = 0x887A_000Au32 as i32;
const NO_INTERFACE: i32 = 0x8000_4002u32 as i32;
const FAIL: i32 = 0x8000_4005u32 as i32;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct HeapShape {
    pub heap_type: u32,
    pub count: u32,
    pub flags: u32,
    pub node_mask: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RtvShape {
    pub resource: usize,
    pub resource_cookie: u64,
    pub format: u32,
    pub dimension: u32,
    pub mip_slice: u32,
    pub first_array_slice: u32,
    pub array_size: u32,
    pub plane_slice: u32,
    pub read_only_flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DescriptorInfo {
    pub version: u32,
    pub bytes: u32,
    pub initialized: u32,
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub generation: u64,
    pub resource_cookie: u64,
    pub reserved: u64,
}

pub fn visit_heap(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields {
        ($($name:ident),*) => {
            $(field(stringify!($name), "u32", core::mem::offset_of!(HeapShape, $name));)*
        };
    }
    fields!(heap_type, count, flags, node_mask);
}
pub fn visit_view(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields {
        ($($name:ident:$kind:ident),*) => {
            $(field(stringify!($name), stringify!($kind), core::mem::offset_of!(RtvShape, $name));)*
        };
    }
    fields!(resource: usize, resource_cookie: u64, format: u32, dimension: u32,
        mip_slice: u32, first_array_slice: u32, array_size: u32, plane_slice: u32, read_only_flags: u32);
}
pub fn visit_info(mut field: impl FnMut(&str, &str, usize)) {
    macro_rules! fields {
        ($($name:ident:$kind:ident),*) => {
            $(field(stringify!($name), stringify!($kind), core::mem::offset_of!(DescriptorInfo, $name));)*
        };
    }
    fields!(version: u32, bytes: u32, initialized: u32, width: u32, height: u32,
        format: u32, generation: u64, resource_cookie: u64, reserved: u64);
}

impl HeapShape {
    fn supported(&self) -> bool {
        (if self.heap_type == HEAP_TYPE_RESOURCE {
            matches!(self.flags, HEAP_CPU_VISIBLE | 3)
        } else {
            matches!(self.heap_type, HEAP_TYPE_RTV | HEAP_TYPE_DSV)
                && self.flags == HEAP_CPU_VISIBLE
        }) && self.count != 0
            && self.count <= MAX_DESCRIPTORS
            && self.node_mask <= SINGLE_NODE_MASK
    }

    fn supported_public(&self) -> bool {
        let limit = match (self.heap_type,self.flags) {
            (HEAP_TYPE_RESOURCE | HEAP_TYPE_SAMPLER | HEAP_TYPE_RTV | HEAP_TYPE_DSV,HEAP_CPU_VISIBLE) => u32::MAX,
            (HEAP_TYPE_RESOURCE,3) => 1_000_000,
            (HEAP_TYPE_SAMPLER,3) => 2048,
            _ => return false,
        };
        self.count != 0 && self.count <= limit && self.node_mask <= SINGLE_NODE_MASK
    }
    fn arena_bytes(&self) -> Option<usize> {
        (self.count as usize).checked_mul(DESCRIPTOR_BYTES as usize)
    }
}
impl RtvShape {
    fn supported(&self) -> bool {
        native_images::supported_attachment_format(self.format)
            && !matches!(self.format,19|39|44|53)
            && (!native_images::supported_depth_format(self.format)
                || self.dimension != VIEW_TEXTURE3D)
            && matches!(
                self.dimension,
                VIEW_TEXTURE1D | VIEW_TEXTURE2D | VIEW_TEXTURE3D
            )
            && self.array_size != 0
            && self.plane_slice == 0
            && self.read_only_flags & !(READ_ONLY_DEPTH | READ_ONLY_STENCIL) == 0
            && (native_images::supported_depth_format(self.format) || self.read_only_flags == 0)
    }
}

unsafe extern "C" {
    fn ql_dx12_policy_lock();
    fn ql_dx12_policy_unlock();
    fn ql_dx12_native_parent_status(adapter: usize) -> i32;
    fn ql_dx12_cpu_descriptor_allocate(bytes: usize, output: *mut usize) -> i32;
    fn ql_dx12_cpu_descriptor_free(address: usize);
    fn ql_dx12_native_image_framebuffer_layer_limit(adapter:usize)->u32;
    fn ql_dx12_native_image_view_create_typed_mips(adapter:usize,image:u64,layer:u32,layers:u32,flags:u32,mip:u32,mips:u32,format:u32,output:*mut usize)->i32;
    fn ql_dx12_native_image_view_create_mapped_mips(adapter:usize,image:u64,layer:u32,layers:u32,flags:u32,mip:u32,mips:u32,format:u32,mapping:u32,min_lod_bits:u32,output:*mut usize)->i32;
    fn ql_dx12_vk_image_view_destroy(owner: usize);
}

struct Arena {
    address: usize,
    bytes: usize,
}
struct View {
    owner: usize,
    image: Option<ImageLease>,
    adapter: usize,
    generation: u64,
    resource_cookie: u64,
    layer_count: u32,
    read_only_flags: u32,
    references: u32,
    shape: RtvShape,
}
fn release_view(view: View) {
    if view.owner!=0{unsafe { ql_dx12_vk_image_view_destroy(view.owner) };}
    if let Some(image)=view.image {native_images::release_initialized_image(image);}
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Vacant,
    Creating,
    Live,
    Retiring,
}
// The x64 freestanding UMD uses the Windows process heap. Allocate only
// the descriptor class used by this heap and initialize valid Rust values.
struct HeapArray<T> {
    data: core::ptr::NonNull<T>,
    len: usize,
}
impl<T> HeapArray<T> {
    const fn empty() -> Self {
        Self { data: core::ptr::NonNull::dangling(), len: 0 }
    }
}
impl<T: Default> HeapArray<T> {
    fn new(len: usize) -> Result<Self, i32> {
        if len == 0 { return Ok(Self::empty()); }
        let layout = core::alloc::Layout::array::<T>(len).map_err(|_| NO_MEMORY)?;
        debug_assert!(layout.align() <= 16);
        let raw = unsafe { ql_dx12_native_recording_allocate(layout.size()) }.cast::<T>();
        let data = core::ptr::NonNull::new(raw).ok_or(NO_MEMORY)?;
        for i in 0..len {
            unsafe { data.as_ptr().add(i).write(T::default()) };
        }
        Ok(Self { data, len })
    }
}
impl<T> core::ops::Deref for HeapArray<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        unsafe { core::slice::from_raw_parts(self.data.as_ptr(), self.len) }
    }
}
impl<T> core::ops::DerefMut for HeapArray<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        unsafe { core::slice::from_raw_parts_mut(self.data.as_ptr(), self.len) }
    }
}
impl<T> Drop for HeapArray<T> {
    fn drop(&mut self) {
        if self.len != 0 {
            unsafe {
                core::ptr::drop_in_place(&mut self[..]);
                ql_dx12_native_recording_free(self.data.as_ptr().cast());
            }
        }
    }
}
unsafe extern "C" {
    fn ql_dx12_native_recording_allocate(bytes: usize) -> *mut core::ffi::c_void;
    fn ql_dx12_native_recording_free(ptr: *mut core::ffi::c_void);
}
struct Heap {
    state: State,
    operating: bool,
    device: usize,
    device_cookie: u64,
    storage: usize,
    cookie: u64,
    claim: u64,
    count: usize,
    heap_type: u32,
    flags: u32,
    gpu_start: u64,
    references: u32,
    buffers: HeapArray<Option<BufferView>>,
    samplers: HeapArray<Option<SamplerView>>,
    arena: Option<Arena>,
    slots: HeapArray<Option<View>>,
}
impl Heap {
    const fn vacant() -> Self {
        Self {
            state: State::Vacant,
            operating: false,
            device: 0,
            device_cookie: 0,
            storage: 0,
            cookie: 0,
            claim: 0,
            count: 0,
            heap_type: 0,
            flags: 0,
            gpu_start: 0,
            references: 0,
            buffers: HeapArray::empty(),
            samplers: HeapArray::empty(),
            arena: None,
            slots: HeapArray::empty(),
        }
    }
}
struct Registry {
    heaps: Slots<Heap>,
    next_generation: u64,
    next_gpu: u64,
}
impl Registry {
    const fn new() -> Self {
        Self {
            heaps: Slots::new(),
            next_generation: 1,
            next_gpu: 0x1_0000_0000,
        }
    }

    fn heap(&self, device: usize, cookie: u64, storage: usize, heap_cookie: u64) -> Option<usize> {
        self.heaps.iter().position(|heap| {
            heap.state == State::Live
                && heap.device == device
                && heap.device_cookie == cookie
                && heap.storage == storage
                && heap.cookie == heap_cookie
        })
    }

    fn slot(&self, device: usize, cookie: u64, address: usize) -> Option<(usize, usize)> {
        self.heaps.iter().enumerate().find_map(|(index, heap)| {
            if heap.state != State::Live || heap.device != device || heap.device_cookie != cookie {
                return None;
            }
            let arena = heap.arena.as_ref()?;
            let offset = address.checked_sub(arena.address)?;

            if offset >= arena.bytes || !offset.is_multiple_of(DESCRIPTOR_BYTES as usize) {
                return None;
            }
            let slot = offset / DESCRIPTOR_BYTES as usize;
            (slot < heap.count).then_some((index, slot))
        })
    }
}
struct Shared(UnsafeCell<Registry>);
// All native registries share one policy lock. Only local storage growth/free
// occurs under it;owner,Vulkan and runtime calls stay outside.
unsafe impl Sync for Shared {}
static REGISTRY: Shared = Shared(UnsafeCell::new(Registry::new()));
fn with_registry<T>(operation: impl FnOnce(&mut Registry) -> T) -> T {
    unsafe {
        ql_dx12_policy_lock();
        let registry=&mut *REGISTRY.0.get();
        let result=operation(registry);
        registry.heaps.release_empty(|heap|heap.state==State::Vacant);
        ql_dx12_policy_unlock();
        result
    }
}
fn release_claim(claim: u64) {
    assert_eq!(
        native_objects::ql_dx12_native_external_child_release(claim),
        0,
        "native descriptor heap owns child and arena exclusion"
    );
}
fn cleanup_heap(mut heap: Heap) {
    for view in heap.slots.iter_mut().filter_map(Option::take) {
        release_view(view);
    }
    for view in heap.buffers.iter_mut().filter_map(Option::take) {
        release_buffer_view(view);
    }
    for view in heap.samplers.iter_mut().filter_map(Option::take) {
        release_sampler_view(view);
    }
    if let Some(arena) = heap.arena {
        unsafe { ql_dx12_cpu_descriptor_free(arena.address) };
    }
    // Global bounds exclusion remains claimed through all view destruction,
    // image-reference release and actual free. No descriptor lookup remains.
    release_claim(heap.claim);
}

fn query_status(device: usize, cookie: u64) -> i32 {
    let lease = match native_objects::retain_device_query(device, cookie) {
        Ok(lease) => lease,
        Err(status) => return status,
    };
    let status = unsafe { ql_dx12_native_parent_status(lease.adapter()) };
    let admitted = if status < 0 {
        status
    } else {
        native_objects::with_device_admission(device, cookie, || Ok(()))
            .map(|_| 0)
            .unwrap_or_else(|status| status)
    };
    native_objects::release_device_query(lease);
    admitted
}

/// C passes a valid immutable normalized descriptor. Size queries never allocate
/// an arena, create a view or expose shader-visible/GPU descriptor storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_descriptor_size(
    device: usize,
    cookie: u64,
    shape: *const HeapShape,
) -> usize {
    unsafe { descriptor_size(device, cookie, shape, false) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_descriptor_size_public(
    device: usize,
    cookie: u64,
    shape: *const HeapShape,
) -> usize {
    unsafe { descriptor_size(device, cookie, shape, true) }
}
unsafe fn descriptor_size(
    device: usize,
    cookie: u64,
    shape: *const HeapShape,
    public: bool,
) -> usize {
    if shape.is_null()
        || !(if public {
            unsafe { shape.read() }.supported_public()
        } else {
            unsafe { shape.read() }.supported()
        })
        || query_status(device, cookie) < 0
    {
        return 0;
    }
    STORAGE_BYTES
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_descriptor_increment(
    device: usize,
    cookie: u64,
    heap_type: u32,
) -> u32 {
    if matches!(
        heap_type,
        HEAP_TYPE_RESOURCE | HEAP_TYPE_RTV | HEAP_TYPE_DSV
    ) && query_status(device, cookie) >= 0
    {
        DESCRIPTOR_BYTES
    } else {
        0
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_descriptor_increment_public(
    device: usize,
    cookie: u64,
    heap_type: u32,
) -> u32 {
    if heap_type == HEAP_TYPE_SAMPLER {
        if query_status(device, cookie) >= 0 {
            DESCRIPTOR_BYTES
        } else {
            0
        }
    } else {
        ql_dx12_native_descriptor_increment(device, cookie, heap_type)
    }
}

/// Runtime storage and the distinct C-local cookie output stay valid throughout
/// this call. Actual arena ownership is globally range-claimed before publishing
/// the heap. On failure no caller storage is modified and cleanup occurs unlocked.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_descriptor_create(
    device: usize,
    device_cookie: u64,
    storage: usize,
    shape: *const HeapShape,
    output: *mut u64,
) -> i32 {
    unsafe { descriptor_create(device, device_cookie, storage, shape, output, false) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_descriptor_create_public(
    device: usize,
    device_cookie: u64,
    storage: usize,
    shape: *const HeapShape,
    output: *mut u64,
) -> i32 {
    unsafe { descriptor_create(device, device_cookie, storage, shape, output, true) }
}
unsafe fn descriptor_create(
    device: usize,
    device_cookie: u64,
    storage: usize,
    shape: *const HeapShape,
    output: *mut u64,
    public: bool,
) -> i32 {
    if shape.is_null() || output.is_null() {
        return INVALID;
    }
    let shape = unsafe { shape.read() };

    if !(if public {
        shape.supported_public()
    } else {
        shape.supported()
    }) {
        return INVALID;
    }
    let Some(bytes) = shape
        .arena_bytes()
        .filter(|bytes| *bytes != 0 && *bytes <= isize::MAX as usize)
    else {
        return INVALID;
    };
    let count = shape.count as usize;
    let mut heap_storage = Heap::vacant();
    let allocated = match shape.heap_type {
        HEAP_TYPE_RESOURCE => HeapArray::new(count).map(|slots| heap_storage.buffers = slots),
        HEAP_TYPE_SAMPLER => HeapArray::new(count).map(|slots| heap_storage.samplers = slots),
        _ => HeapArray::new(count).map(|slots| heap_storage.slots = slots),
    };
    if let Err(status) = allocated { return status; }
    let (claim, _, cookie) =
        match native_objects::claim_one(device, device_cookie, storage, KIND_DESCRIPTOR_HEAP) {
            Ok(claim) => claim,
            Err(status) => return status,
        };
    let index = with_registry(|registry| {
        if !public && registry.heaps.iter().filter(|heap|heap.state!=State::Vacant).count()>=MAX_HEAPS{return None;}
        let index=registry.heaps.reserve(|heap|heap.state==State::Vacant,Heap::vacant).ok()?;
        let gpu_start = if shape.flags & HEAP_SHADER_VISIBLE != 0 {
            let start = registry.next_gpu;
            registry.next_gpu = start.checked_add((bytes as u64 + u64::from(DESCRIPTOR_BYTES)).max(4096))?;
            start
        } else {
            0
        };
        registry.heaps[index] = Heap {
            state: State::Creating,
            device,
            device_cookie,
            storage,
            cookie,
            claim,
            count: shape.count as usize,
            heap_type: shape.heap_type,
            flags: shape.flags,
            gpu_start,
            ..heap_storage
        };
        Some(index)
    });
    let Some(index) = index else {
        release_claim(claim);
        return NO_MEMORY;
    };
    let mut address = 0;
    let status = unsafe { ql_dx12_cpu_descriptor_allocate(bytes, &mut address) };
    let mut status = if status >= 0
        && (address == 0
            || !address.is_multiple_of(DESCRIPTOR_BYTES as usize)
            || address.checked_add(bytes).is_none())
    {
        FAIL
    } else {
        status
    };

    if address != 0 {
        with_registry(|registry| registry.heaps[index].arena = Some(Arena { address, bytes }));
    }
    if status >= 0 {
        status = native_objects::register_descriptor_arena(claim, address, bytes);
    }
    if status >= 0 {
        status = native_objects::ql_dx12_native_external_child_publish(claim);
    }
    if status < 0 {
        let heap = with_registry(|registry| {
            core::mem::replace(
                &mut registry.heaps[index],
                Heap {
                    state: State::Retiring,
                    ..Heap::vacant()
                },
            )
        });
        cleanup_heap(heap);
        with_registry(|registry| registry.heaps[index] = Heap::vacant());
        return status;
    }
    with_registry(|registry| registry.heaps[index].state = State::Live);
    unsafe { output.write(cookie) };
    0
}

/// Cleanup is permitted after native or selected-device terminal loss. Operating
/// views keep the complete heap, arena, image and native parent retained until
/// the external construction or replacement cleanup has finished.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_descriptor_retire(
    device: usize,
    device_cookie: u64,
    storage: usize,
    cookie: u64,
) -> i32 {
    let owned = with_registry(|registry| {
        let index = registry
            .heap(device, device_cookie, storage, cookie)
            .ok_or(INVALID)?;

        if registry.heaps[index].operating
            || registry.heaps[index].references != 0
            || registry.heaps[index]
                .buffers
                .iter()
                .flatten()
                .any(|v| v.references != 0)
            || registry.heaps[index]
                .slots
                .iter()
                .flatten()
                .any(|view| view.references != 0)
        {
            return Err(BUSY);
        }
        let heap = core::mem::replace(
            &mut registry.heaps[index],
            Heap {
                state: State::Retiring,
                ..Heap::vacant()
            },
        );
        Ok((index, heap))
    });
    match owned {
        Ok((index, heap)) => {
            cleanup_heap(heap);
            with_registry(|registry| registry.heaps[index] = Heap::vacant());
            0
        }
        Err(status) => status,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_descriptor_cpu_start(
    device: usize,
    device_cookie: u64,
    storage: usize,
    cookie: u64,
    output: *mut usize,
) -> i32 {
    if output.is_null() {
        return INVALID;
    }
    let status = query_status(device, device_cookie);

    if status < 0 {
        return status;
    }
    let result = native_objects::with_device_admission(device, device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let index = registry
            .heap(device, device_cookie, storage, cookie)
            .ok_or(INVALID)?;
        let heap = &registry.heaps[index];

        if heap.operating {
            return Err(BUSY);
        }
        Ok(heap
            .arena
            .as_ref()
            .expect("live heap owns actual arena")
            .address)
    });
    match result {
        Ok(address) => {
            unsafe { output.write(address) };
            0
        }
        Err(status) => status,
    }
}

fn finish_operation(index: usize, cookie: u64) {
    with_registry(|registry| {
        let heap = &mut registry.heaps[index];
        assert!(
            heap.state == State::Live && heap.cookie == cookie && heap.operating,
            "operating descriptor pins exact heap generation"
        );
        heap.operating = false;
    });
}

/// C supplies one immutable original-R0 RTV snapshot. Destination is an opaque
/// actual CPU arena address; only range/stride arithmetic resolves it. Existing
/// descriptor ownership remains unchanged until real view creation and atomic
/// fault admission both succeed. No foreign CPU handle is dereferenced.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_descriptor_create_rtv(
    device: usize,
    cookie: u64,
    shape: *const RtvShape,
    destination: usize,
) -> i32 {
    unsafe { create_attachment(device, cookie, shape, destination, HEAP_TYPE_RTV,false) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_descriptor_create_dsv(
    device: usize,
    cookie: u64,
    shape: *const RtvShape,
    destination: usize,
) -> i32 {
    unsafe { create_attachment(device, cookie, shape, destination, HEAP_TYPE_DSV,false) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_descriptor_create_attachment_public(
    device:usize,cookie:u64,shape:*const RtvShape,destination:usize,heap_type:u32,
)->i32{
    if !matches!(heap_type,HEAP_TYPE_RTV|HEAP_TYPE_DSV){return INVALID;}
    unsafe{create_attachment(device,cookie,shape,destination,heap_type,true)}
}
unsafe fn create_attachment(
    device: usize,
    device_cookie: u64,
    shape: *const RtvShape,
    destination: usize,
    heap_type: u32,
    public:bool,
) -> i32 {
    if shape.is_null() {
        return INVALID;
    }
    let shape = unsafe { shape.read() };

    if (!public && shape.resource==0) || !shape.supported()
        || (native_images::supported_depth_format(shape.format) != (heap_type == HEAP_TYPE_DSV))
    {
        return INVALID;
    }
    let owned = native_objects::with_device_admission(device, device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let (index, slot) = registry
            .slot(device, device_cookie, destination)
            .ok_or(INVALID)?;
        let heap = &mut registry.heaps[index];

        if heap.heap_type != heap_type {
            return Err(INVALID);
        }
        if heap.operating {
            return Err(BUSY);
        }
        if heap.slots[slot]
            .as_ref()
            .is_some_and(|view| view.references != 0)
        {
            return Err(BUSY);
        }
        heap.operating = true;
        Ok((index, slot, heap.cookie))
    });
    let (index, slot, cookie) = match owned {
        Ok(owned) => owned,
        Err(status) => return status,
    };
    let candidate=match prepare_attachment_view(device,device_cookie,shape){
        Ok(view)=>view,Err(status)=>{finish_operation(index,cookie);return status;}
    };
    let mut candidate = Some(candidate);
    let committed = native_objects::with_device_admission(device, device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let generation = registry.next_generation;
        let next_generation = generation.checked_add(1).ok_or(NO_MEMORY)?;
        let heap = &mut registry.heaps[index];
        assert!(
            heap.state == State::Live && heap.cookie == cookie && heap.operating,
            "constructor pins descriptor heap across external view creation"
        );
        let mut view = candidate
            .take()
            .expect("candidate uniquely owns view and image");
        view.generation = generation;
        let previous = heap.slots[slot].replace(view);
        let arena = heap
            .arena
            .as_ref()
            .expect("live heap owns CPU descriptor storage");
        // This is a driver-owned u64 descriptor payload. No foreign pointer is
        // read, and metadata never embeds a raw Vulkan handle in CPU slot bytes.
        unsafe { (arena.address as *mut u64).add(slot).write(generation) };
        registry.next_generation = next_generation;
        Ok(previous)
    });
    match committed {
        Ok(previous) => {
            if let Some(previous) = previous {
                release_view(previous);
            }
            finish_operation(index, cookie);
            0
        }
        Err(status) => {
            release_view(candidate.expect("failed admission retains candidate"));
            finish_operation(index, cookie);
            status
        }
    }
}

fn prepare_attachment_view(device:usize,device_cookie:u64,shape:RtvShape)->Result<View,i32>{
    if shape.resource==0 {
        if shape.resource_cookie!=0{return Err(INVALID);}
        let lease=native_objects::retain_device_query(device,device_cookie)?;
        let adapter=lease.adapter();native_objects::release_device_query(lease);
        return Ok(View{owner:0,image:None,adapter,generation:0,resource_cookie:0,
            layer_count:shape.array_size,read_only_flags:shape.read_only_flags,references:0,shape});
    }
    let image = match native_images::retain_descriptor_image(
        device,
        device_cookie,
        shape.resource,
        shape.resource_cookie,
    ) {
        Ok(image) => image,
        Err(status) => {
            return Err(status);
        }
    };
    let dimension = match image.resource_type() {
        native_images::IMAGE_RESOURCE_TEXTURE1D => VIEW_TEXTURE1D,
        native_images::IMAGE_RESOURCE_TEXTURE2D => VIEW_TEXTURE2D,
        native_images::IMAGE_RESOURCE_TEXTURE3D => VIEW_TEXTURE3D,
        _ => unreachable!("retained image has an admitted type"),
    };
    let layer_count = if dimension == VIEW_TEXTURE3D && shape.array_size == u32::MAX {
        image.view_slices_at(shape.mip_slice).saturating_sub(shape.first_array_slice)
    } else {
        shape.array_size
    };
    if !image.attachment_allowed() || !image.attachment_view_format(shape.format)
        || dimension != shape.dimension
        || layer_count == 0
        || shape
            .first_array_slice
            .checked_add(layer_count)
            .is_none_or(|end| end > image.view_slices_at(shape.mip_slice))
    {
        native_images::release_initialized_image(image);
        return Err(INVALID);
    }
    let mut owner = 0;
    let status = if image.logical(){0}else{unsafe {
        ql_dx12_native_image_view_create_typed_mips(
            image.adapter(),
            image.token(),
            shape.first_array_slice,
            layer_count,
            shape.read_only_flags,
            shape.mip_slice,1,
            if !image.is_depth() && native_images::formats::color_typeless(image.format()){shape.format}else{0},
            &mut owner,
        )
    }};
    let status = if status >= 0 && owner == 0 && !image.logical() {
        FAIL
    } else {
        status
    };
    // The selected adapter can fail after construction returns. Check again
    // outside the lock before the final atomic native-context admission.
    let status = if status >= 0 {
        unsafe { ql_dx12_native_parent_status(image.adapter()) }
    } else {
        status
    };
    let candidate = View {
        owner,
        adapter:image.adapter(),
        image:Some(image),
        generation: 0,
        resource_cookie: shape.resource_cookie,
        layer_count,
        read_only_flags: shape.read_only_flags,
        references: 0,
        shape: RtvShape {
            array_size: layer_count,
            ..shape
        },
    };

    if status<0 {release_view(candidate);return Err(status);}
    Ok(candidate)
}

/// Query contains only consumed current-slot metadata. An address that an
/// allocator later reuses cannot encode a past heap generation; old handles
/// become invalid at retirement and callers must obey that lifetime contract.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_descriptor_query(
    device: usize,
    device_cookie: u64,
    address: usize,
    bytes: u32,
    output: *mut DescriptorInfo,
) -> i32 {
    if output.is_null() || bytes as usize != core::mem::size_of::<DescriptorInfo>() {
        return INVALID;
    }
    let result = native_objects::with_device_admission(device, device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let (index, slot) = registry
            .slot(device, device_cookie, address)
            .ok_or(INVALID)?;
        let heap = &registry.heaps[index];

        if heap.operating {
            return Err(BUSY);
        }
        if !matches!(heap.heap_type, HEAP_TYPE_RTV | HEAP_TYPE_DSV) {
            return Err(INVALID);
        }
        let mut info = DescriptorInfo {
            version: INFO_VERSION,
            bytes: core::mem::size_of::<DescriptorInfo>() as u32,
            ..DescriptorInfo::default()
        };

        if let Some(view) = &heap.slots[slot] {
            info.initialized = 1;
            (info.width, info.height) = view.image.as_ref().map_or((0,0),ImageLease::extent);
            info.format = view.shape.format;
            info.generation = view.generation;
            info.resource_cookie = view.resource_cookie;
        }
        Ok(info)
    });
    match result {
        Ok(info) => {
            unsafe { output.write(info) };
            0
        }
        Err(status) => status,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_descriptor_output_available(address: usize, bytes: usize) -> u8 {
    native_objects::ql_dx12_native_output_available(address, bytes)
}

/// A unique recorded-command reference to one exact initialized RTV generation.
/// The slot owns its actual view and initialized image lease while referenced;
/// overwrite and heap retirement cannot destroy either until this owner releases.
pub struct RtvLease {
    address: usize,
    heap_index: usize,
    heap_cookie: u64,
    slot: usize,
    generation: u64,
    adapter: usize,
    owner: usize,
    extent: (u32, u32),
    format: u32,
    sample_count: u32,
    layer_count: u32,
    read_only_flags: u32,
    image_token: u64,
    first_layer: u32,
    resource_type: u32,
    resource:usize,
    resource_cookie:u64,
    deferred:bool,
    temporary_owner:usize,
    current_image:Option<ImageLease>,
}
impl RtvLease {
    /// The recording retains the exact view generation,including logical views.
    #[allow(dead_code)]
    pub(crate) unsafe fn names_allocation_locked(&self,allocation:u32)->bool{
        let r=unsafe{&*REGISTRY.0.get()};let h=&r.heaps[self.heap_index];
        let v=h.slots[self.slot].as_ref().expect("retained RTV slot");
        assert!(h.state==State::Live && h.cookie==self.heap_cookie && v.generation==self.generation && v.references!=0);
        v.image.as_ref().is_some_and(|image|unsafe{image.names_allocation_locked(allocation)})
    }

    /// Distinct views of one image must not alias writable subresources in the
    /// same rendering scope. A 3D image has one mip subresource, even when its
    /// framebuffer views select different slices.
    pub fn overlaps(&self, other: &Self) -> bool {
        self.resource!=0 && other.resource!=0 && self.adapter == other.adapter
            && ((self.resource==other.resource && self.resource_cookie==other.resource_cookie) ||
                (self.image_token()!=0 && self.image_token()==other.image_token()))
            && (self.resource_type == native_images::IMAGE_RESOURCE_TEXTURE3D
                || u64::from(self.first_layer)
                    < u64::from(other.first_layer) + u64::from(other.layer_count)
                    && u64::from(other.first_layer)
                        < u64::from(self.first_layer) + u64::from(self.layer_count))
    }

    pub fn is_null(&self)->bool{self.resource==0}
    pub fn image_token(&self) -> u64 { self.current_image.as_ref().map_or(self.image_token,ImageLease::token) }
    pub unsafe fn accept_simultaneous_use_locked(&self,device:usize,cookie:u64){
        if self.resource!=0{unsafe{native_images::accept_simultaneous_image_use_locked(device,cookie,self.resource,self.resource_cookie);}}
    }

    pub fn caller_address(&self) -> usize {
        self.address
    }
    pub fn adapter(&self) -> usize {
        self.adapter
    }

    pub fn owner(&self) -> usize {
        if self.temporary_owner!=0{self.temporary_owner}else{self.owner}
    }

    pub fn extent(&self) -> (u32, u32) {
        self.extent
    }

    pub fn read_only_flags(&self) -> u32 {
        self.read_only_flags
    }

    pub fn layer_count(&self) -> u32 {
        self.layer_count
    }

    pub fn sample_count(&self) -> u32 {
        self.sample_count
    }

    pub fn format(&self) -> u32 {
        self.format
    }
}

pub fn retain_rtv(device: usize, cookie: u64, address: usize) -> Result<RtvLease, i32> {
    retain_attachment(device, cookie, address, HEAP_TYPE_RTV)
}
pub fn retain_dsv(device: usize, cookie: u64, address: usize) -> Result<RtvLease, i32> {
    retain_attachment(device, cookie, address, HEAP_TYPE_DSV)
}
fn retain_attachment(
    device: usize,
    device_cookie: u64,
    address: usize,
    heap_type: u32,
) -> Result<RtvLease, i32> {
    let lease = native_objects::with_device_admission(device, device_cookie, || {
        // Native admission owns the shared policy lock. Only this pure slot
        // lookup and checked reference commit may run here, without nested locks.
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let (heap_index, slot) = registry
            .slot(device, device_cookie, address)
            .ok_or(INVALID)?;
        let heap = &mut registry.heaps[heap_index];

        if heap.heap_type != heap_type {
            return Err(INVALID);
        }
        if heap.operating {
            return Err(BUSY);
        }
        let view = heap.slots[slot].as_mut().ok_or(INVALID)?;
        view.references = view.references.checked_add(1).ok_or(BUSY)?;
        Ok(RtvLease {
            address,
            heap_index,
            heap_cookie: heap.cookie,
            slot,
            generation: view.generation,
            adapter: view.adapter,
            owner: view.owner,
            extent: view.image.as_ref().map_or((0,0),|image|((image.extent().0>>view.shape.mip_slice).max(1),(image.extent().1>>view.shape.mip_slice).max(1))),
            format: view.shape.format,
            sample_count: view.image.as_ref().map_or(0,ImageLease::sample_count),
            layer_count: view.layer_count,
            read_only_flags: view.read_only_flags,
            image_token: view.image.as_ref().map_or(0,|image|if image.logical(){0}else{image.token()}),
            resource:view.shape.resource,resource_cookie:view.resource_cookie,deferred:view.image.as_ref().is_some_and(ImageLease::logical),
            temporary_owner:0,current_image:None,
            first_layer: view.shape.first_array_slice,
            resource_type: view.image.as_ref().map_or(view.shape.dimension,ImageLease::resource_type),
        })
    })?;
    let status = unsafe { ql_dx12_native_parent_status(lease.adapter) };

    if status < 0 {
        release_rtv(lease);
        return Err(status);
    }

    Ok(lease)
}

/// The submitting queue owns this lease exclusively and excludes remapping.
pub fn hydrate_rtv(lease:&mut RtvLease)->Result<(),i32>{
    let (device,cookie,shape)=with_registry(|r|{
        let h=&r.heaps[lease.heap_index];let v=h.slots[lease.slot].as_ref().expect("retained attachment slot");
        assert!(h.state==State::Live && h.cookie==lease.heap_cookie && v.generation==lease.generation && v.references!=0);
        if let Some(image)=v.image.as_ref(){unsafe{image.current_token_locked()}?;}
        Ok::<_,i32>((h.device,h.device_cookie,v.shape))
    })?;
    if !lease.deferred{return Ok(());}
    assert!(lease.temporary_owner==0 && lease.current_image.is_none());
    let image=native_images::retain_initialized_image(device,cookie,lease.resource,lease.resource_cookie)?;
    let mut owner=0;
    let status=unsafe{ql_dx12_native_image_view_create_typed_mips(image.adapter(),image.token(),shape.first_array_slice,lease.layer_count,
        shape.read_only_flags,shape.mip_slice,1,if !image.is_depth() && native_images::formats::color_typeless(image.format()){shape.format}else{0},&mut owner)};
    if status<0 || owner==0{native_images::release_initialized_image(image);return Err(if status<0{status}else{FAIL});}
    lease.temporary_owner=owner;lease.current_image=Some(image);Ok(())
}
pub fn clear_rtv_submission(lease:&mut RtvLease){
    if lease.temporary_owner!=0{unsafe{ql_dx12_vk_image_view_destroy(lease.temporary_owner)};lease.temporary_owner=0;}
    if let Some(image)=lease.current_image.take(){native_images::release_initialized_image(image);}
}
pub fn release_rtv(mut lease: RtvLease) {
    clear_rtv_submission(&mut lease);
    with_registry(|registry| {
        let heap = &mut registry.heaps[lease.heap_index];
        assert!(
            heap.state == State::Live && heap.cookie == lease.heap_cookie,
            "recorded RTV pins exact live descriptor heap"
        );
        let view = heap.slots[lease.slot]
            .as_mut()
            .expect("recorded RTV pins initialized slot");
        assert!(
            view.generation == lease.generation
                && view.owner == lease.owner
                && view.references != 0,
            "recorded RTV owns exact view generation reference"
        );
        view.references -= 1;
    });
}

struct CopyScratch<S, V> {
    locations: HeapArray<(usize, usize)>,
    shapes: HeapArray<S>,
    candidates: HeapArray<Option<V>>,
    previous: HeapArray<Option<V>>,
}
impl<S: Default, V> CopyScratch<S, V> {
    fn new(count: usize) -> Result<Self, i32> {
        Ok(Self {
            locations: HeapArray::new(count)?, shapes: HeapArray::new(count)?,
            candidates: HeapArray::new(count)?, previous: HeapArray::new(count)?,
        })
    }
}
/// A descriptor copy owns every participating heap across unlocked Vulkan view
/// construction. Validate the entire flattened request before any mutation;
/// commit all slots together, retaining old views until replacement is complete.
/// CPU handles are opaque range keys and are never dereferenced as foreign data.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_descriptor_copy(
    device: usize,
    device_cookie: u64,
    heap_type: u32,
    count: u32,
    destinations: *const usize,
    sources: *const usize,
) -> i32 {
    if count != 0 {
        if destinations.is_null() || sources.is_null() {
            return INVALID;
        }
        let dst = unsafe { core::slice::from_raw_parts(destinations, count as usize) };
        let src = unsafe { core::slice::from_raw_parts(sources, count as usize) };
        let mut ordered = match HeapArray::new(dst.len()) {
            Ok(slots) => slots, Err(status) => return status,
        };
        ordered.copy_from_slice(dst);
        ordered.sort_unstable();
        if ordered.windows(2).any(|pair| pair[0] == pair[1])
            || src.iter().any(|address| ordered.binary_search(address).is_ok()) {
            return INVALID;
        }
    }
    if heap_type == HEAP_TYPE_SAMPLER {
        return unsafe {
            copy_sampler_descriptors(device, device_cookie, count as usize, destinations, sources)
        };
    }
    if heap_type == HEAP_TYPE_RESOURCE {
        return unsafe {
            copy_buffer_descriptors(device, device_cookie, count as usize, destinations, sources)
        };
    }
    let count = count as usize;
    if !matches!(heap_type, HEAP_TYPE_RTV | HEAP_TYPE_DSV)
        || (count != 0 && (destinations.is_null() || sources.is_null()))
    {
        return INVALID;
    }
    let CopyScratch { mut locations, mut shapes, mut candidates, mut previous } =
        match CopyScratch::<RtvShape, View>::new(count) {
            Ok(scratch) => scratch, Err(status) => return status,
        };
    let mut touched=HeapArray::<bool>::empty();
    let mut cookies=HeapArray::<u64>::empty();
    let validation = native_objects::with_device_admission(device, device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let heaps=if count==0{0}else{registry.heaps.len()};touched=HeapArray::new(heaps)?;cookies=HeapArray::new(heaps)?;
        for i in 0..count {
            let destination = unsafe { destinations.add(i).read() };
            let source = unsafe { sources.add(i).read() };
            let (dst_heap, dst_slot) = registry
                .slot(device, device_cookie, destination)
                .ok_or(INVALID)?;
            let (src_heap, src_slot) = registry
                .slot(device, device_cookie, source)
                .ok_or(INVALID)?;
            for h in [dst_heap, src_heap] {
                let heap = &registry.heaps[h];
                if heap.heap_type != heap_type {
                    return Err(INVALID);
                }
                if heap.operating {
                    return Err(BUSY);
                }
                touched[h] = true;
                cookies[h] = heap.cookie;
            }
            if registry.heaps[dst_heap].slots[dst_slot]
                .as_ref()
                .is_some_and(|v| v.references != 0)
            {
                return Err(BUSY);
            }
            let view = registry.heaps[src_heap].slots[src_slot]
                .as_ref()
                .ok_or(INVALID)?;
            shapes[i] = view.shape;
            locations[i] = (dst_heap, dst_slot);
        }
        registry
            .next_generation
            .checked_add(count as u64)
            .ok_or(NO_MEMORY)?;
        for (h, used) in touched.iter().enumerate() {
            if *used {
                registry.heaps[h].operating = true;
            }
        }
        Ok(())
    });
    if let Err(status) = validation {
        return status;
    }
    let finish = || {
        with_registry(|registry| {
            for (h, used) in touched.iter().enumerate() {
                if *used {
                    assert!(
                        registry.heaps[h].state == State::Live
                            && registry.heaps[h].cookie == cookies[h]
                            && registry.heaps[h].operating,
                        "descriptor transaction retains exact heap generations"
                    );
                    registry.heaps[h].operating = false;
                }
            }
        })
    };
    let mut status = 0;
    for i in 0..count {
        let shape = shapes[i];
        match prepare_attachment_view(device,device_cookie,shape){
            Ok(view)=>candidates[i]=Some(view),Err(error)=>{status=error;break;}
        }

    }
    if status >= 0 {
        status = query_status(device, device_cookie);
    }
    if status >= 0 {
        status = native_objects::with_device_admission(device, device_cookie, || {
            let registry = unsafe { &mut *REGISTRY.0.get() };
            let start = registry.next_generation;
            let next = start.checked_add(count as u64).ok_or(NO_MEMORY)?;
            for i in 0..count {
                let (h, slot) = locations[i];
                let heap = &mut registry.heaps[h];
                assert!(heap.state == State::Live && heap.cookie == cookies[h] && heap.operating);
                let mut view = candidates[i]
                    .take()
                    .expect("prepared descriptor owns cloned view");
                view.generation = start + i as u64;
                previous[i] = heap.slots[slot].replace(view);
                let arena = heap
                    .arena
                    .as_ref()
                    .expect("live heap owns CPU descriptor arena");
                unsafe {
                    (arena.address as *mut u64)
                        .add(slot)
                        .write(start + i as u64)
                };
            }
            registry.next_generation = next;
            Ok(())
        })
        .map(|_| 0)
        .unwrap_or_else(|error| error);
    }
    for view in previous.iter_mut().chain(candidates.iter_mut()).filter_map(Option::take) {
        release_view(view);
    }
    finish();
    status
}

/// Metadata for CPU-produced descriptors. Execution consumers must separately
/// retain a used descriptor generation and a checked native buffer range.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct BufferViewShape {
    pub kind: u32,
    pub format: u32,
    pub resource: usize,
    pub resource_cookie: u64,
    pub address: u64,
    pub offset: u64,
    pub bytes: u64,
    pub stride: u32,
    pub flags: u32,
}
pub fn visit_buffer_view(mut f: impl FnMut(&str, &str, usize)) {
    macro_rules! field {
        ($n:ident,$t:literal) => {
            f(
                stringify!($n),
                $t,
                core::mem::offset_of!(BufferViewShape, $n),
            );
        };
    }
    field!(kind, "u32");
    field!(format, "u32");
    field!(resource, "usize");
    field!(resource_cookie, "u64");
    field!(address, "u64");
    field!(offset, "u64");
    field!(bytes, "u64");
    field!(stride, "u32");
    field!(flags, "u32");
}
/// Additive counter identity; the original buffer-view ABI remains unchanged.
/// The offset addresses the application's 32-bit counter, never an implicit
/// driver-owned value. Its resource can also contain the structured data.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct BufferCounterShape {
    pub resource: usize,
    pub resource_cookie: u64,
    pub offset: u64,
}
pub fn visit_buffer_counter(mut f: impl FnMut(&str, &str, usize)) {
    f("resource", "usize", core::mem::offset_of!(BufferCounterShape, resource));
    f("resource_cookie", "u64", core::mem::offset_of!(BufferCounterShape, resource_cookie));
    f("offset", "u64", core::mem::offset_of!(BufferCounterShape, offset));
}
impl BufferCounterShape {
    fn valid_for(&self, view: &BufferViewShape) -> bool {
        if self.resource == 0 {
            return self.resource_cookie == 0 && self.offset == 0;
        }
        self.resource_cookie != 0 && self.offset % 4096 == 0
            && self.offset.checked_add(4).is_some()
            && view.kind == 4 && view.resource != 0 && view.resource_cookie != 0
            && view.format == 0 && view.flags == 0 && view.stride != 0
            && view.valid()
    }
}
/// Typed clear layout and conversions share the generated format catalog.
pub fn typed_buffer_bytes(format:u32)->Option<u32>{native_images::formats::buffer_texel_bytes(format)}
pub fn typed_buffer_clear_bits(format:u32,values:[u32;4])->Option<[u32;4]>{native_images::formats::buffer_clear_uint_pattern(format,values)}
pub fn typed_buffer_clear_floats(format:u32,values:[u32;4])->Option<[u32;4]>{native_images::formats::buffer_clear_float_pattern(format,values)}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_buffer_uav_texel_bytes(format:u32)->u32{typed_buffer_bytes(format).unwrap_or(0)}
pub fn typed_srv_bytes(format:u32)->Option<u32>{native_images::formats::buffer_srv_bytes(format)}
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_buffer_srv_texel_bytes(format:u32)->u32{typed_srv_bytes(format).unwrap_or(0)}
impl BufferViewShape {
    fn valid(&self) -> bool {
        if (self.resource == 0) != (self.resource_cookie == 0)
            || self.offset.checked_add(self.bytes).is_none()
        {
            return false;
        }
        match self.kind {
            2 => {
                self.format == 0
                    && self.offset == 0
                    && self.stride == 0
                    && self.flags == 0
                    && self.address % 256 == 0
                    && self.bytes % 256 == 0
                    && self.bytes <= 65536
                    && (self.address == 0 || self.bytes != 0)
            }
            3 | 4 => {
                self.address == 0
                    && self.bytes != 0
                    && if self.flags == 1 {
                        self.format == 39
                            && self.stride == 0
                            && self.offset % 16 == 0
                            && self.bytes % 4 == 0
                    } else if let Some(bytes)=if self.kind==3{typed_srv_bytes(self.format)}else{typed_buffer_bytes(self.format)} {
                        self.flags == 0 && self.stride == 0 && self.offset % u64::from(bytes) == 0 && self.bytes % u64::from(bytes) == 0
                    } else {
                        self.flags == 0
                            && self.format == 0
                            && self.stride != 0
                            && self.stride % 4 == 0
                            && self.stride <= 2048
                            && self.offset % u64::from(self.stride) == 0
                            && self.bytes % u64::from(self.stride) == 0
                    }
            }
            _ => false,
        }
    }
}
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct SampledImageShape {
    pub resource: usize,
    pub resource_cookie: u64,
    pub format: u32,
    pub dimension: u32,
    pub first_layer: u32,
    pub layers: u32,
    pub base_mip:u32,
    pub mip_levels:u32,
}
pub fn visit_sampled_image(mut f: impl FnMut(&str, &str, usize)) {
    f("resource", "usize", core::mem::offset_of!(SampledImageShape, resource));
    f("resource_cookie", "u64", core::mem::offset_of!(SampledImageShape, resource_cookie));
    f("format", "u32", core::mem::offset_of!(SampledImageShape, format));
    f("dimension", "u32", core::mem::offset_of!(SampledImageShape, dimension));
    f("first_layer", "u32", core::mem::offset_of!(SampledImageShape, first_layer));
    f("layers", "u32", core::mem::offset_of!(SampledImageShape, layers));
    f("base_mip","u32",core::mem::offset_of!(SampledImageShape,base_mip));
    f("mip_levels","u32",core::mem::offset_of!(SampledImageShape,mip_levels));
}
impl SampledImageShape {
    fn valid(&self) -> bool {
        (self.resource == 0) == (self.resource_cookie == 0)
            && (native_images::supported_color_format(self.format) || matches!(self.format,21|22|46|47))
            && !native_images::formats::block_typeless(self.format)
            && !native_images::formats::color_typeless(self.format)
            && matches!(self.dimension, VIEW_TEXTURE1D | VIEW_TEXTURE2D | VIEW_TEXTURE3D | VIEW_TEXTURECUBE)
            && self.layers != 0
            && (self.dimension!=VIEW_TEXTURECUBE || self.layers%6==0)
    }
}
struct SampledImageView {
    shape: SampledImageShape,
    component_mapping:u32,
    min_lod_bits:u32,
    image: Option<ImageLease>,
    owner: usize,
}
#[derive(Clone, Copy)]
enum ResourceDescriptorShape {
    Buffer(BufferViewShape,u32),
    CounterBuffer(BufferViewShape, BufferCounterShape),
    Image(SampledImageShape,u32,u32),
    StorageImage(SampledImageShape),
}
impl Default for ResourceDescriptorShape {
    fn default() -> Self { Self::Buffer(BufferViewShape::default(),0) }
}
fn prepare_resource_view(shape: ResourceDescriptorShape, device: usize, cookie: u64) -> Result<BufferView, i32> {
    match shape {
        ResourceDescriptorShape::Buffer(shape,mapping) => prepare_buffer_view_options(shape,mapping,device,cookie),
        ResourceDescriptorShape::CounterBuffer(shape, counter) => prepare_counter_buffer_view(shape, counter, device, cookie),
        ResourceDescriptorShape::Image(shape,mapping,min_lod) => prepare_sampled_image_view(shape, device, cookie,false,mapping,min_lod),
        ResourceDescriptorShape::StorageImage(shape)=>prepare_sampled_image_view(shape,device,cookie,true,DEFAULT_COMPONENT_MAPPING,0),
    }
}
fn prepare_sampled_image_view(mut shape: SampledImageShape, device: usize, cookie: u64,storage:bool,component_mapping:u32,min_lod_bits:u32) -> Result<BufferView, i32> {
    let min_lod_bits=normalized_min_lod(min_lod_bits).ok_or(INVALID)?;
    if !valid_component_mapping(component_mapping){return Err(INVALID);}
    if !shape.valid() || (storage && (native_images::formats::color_format(shape.format).is_none() || !native_images::formats::image_storage_format(shape.format) || shape.dimension==VIEW_TEXTURECUBE || shape.mip_levels!=1)){return Err(INVALID);}
    if shape.mip_levels==0{shape.mip_levels=1;}
    let mut owner = 0;
    let image = if shape.resource == 0 {
        if storage && shape.dimension==VIEW_TEXTURE3D && shape.layers==u32::MAX{shape.layers=1;}
        if shape.layers == u32::MAX { return Err(INVALID); }
        None
    } else {
        let image = native_images::retain_descriptor_image(device, cookie, shape.resource, shape.resource_cookie)?;
        let volume=storage && shape.dimension==VIEW_TEXTURE3D;
        if shape.layers==u32::MAX{shape.layers=if volume{image.view_slices_at(shape.base_mip).saturating_sub(shape.first_layer)}else{image.array_layers().saturating_sub(shape.first_layer)};}
        if storage && (!image.storage_allowed() || image.sample_count()!=1 || (volume && shape.first_layer.checked_add(shape.layers).is_none_or(|end|end>image.view_slices_at(shape.base_mip)))){
            native_images::release_initialized_image(image);return Err(INVALID);
        }
        if shape.mip_levels==u32::MAX{shape.mip_levels=image.mip_levels().saturating_sub(shape.base_mip);}
        if shape.base_mip>=image.mip_levels() || shape.mip_levels==0 || shape.mip_levels>image.mip_levels()-shape.base_mip{native_images::release_initialized_image(image);return Err(INVALID);}
        if image.resource_type() != (if shape.dimension==VIEW_TEXTURECUBE{VIEW_TEXTURE2D}else{shape.dimension}) || !image.sampled_view_format(shape.format)
            || (image.sample_count()!=1 && shape.dimension!=VIEW_TEXTURE2D) || shape.layers == 0
            || (shape.dimension==VIEW_TEXTURECUBE && (image.extent().0!=image.extent().1 || shape.layers%6!=0))
            || (!volume && shape.first_layer.checked_add(shape.layers).is_none_or(|end| end > image.array_layers()))
        {
            native_images::release_initialized_image(image);
            return Err(INVALID);
        }
        // Empty logical views retain their full definition. Submission binds a
        // null descriptor, so an empty SRV needs no physical image view.
        // Reserved descriptors retain the logical resource. Construct their
        // physical Vulkan view only when a submission consumes the descriptor.
        let status = if image.logical() || (!storage && empty_sampled_mips(shape,min_lod_bits)){0}else{unsafe {
            ql_dx12_native_image_view_create_mapped_mips(image.adapter(), image.token(), shape.first_layer, shape.layers, if storage{128|if volume{16}else{0}}else if shape.dimension==VIEW_TEXTURE3D{16}else if shape.dimension==VIEW_TEXTURECUBE{if shape.layers==6{32}else{64}}else{4},shape.base_mip,shape.mip_levels,if native_images::stencil_sampled_format(shape.format) || native_images::formats::block_format(shape.format).is_some() || image.format()!=shape.format && (!image.is_depth() && native_images::formats::color_typeless(image.format())){shape.format}else{0},component_mapping,min_lod_bits, &mut owner)
        }};
        if status < 0 {
            native_images::release_initialized_image(image);
            return Err(status);
        }
        Some(image)
    };
    Ok(BufferView {
        shape: BufferViewShape { kind: if storage{7}else{6}, format: shape.format, resource: shape.resource, resource_cookie: shape.resource_cookie, ..BufferViewShape::default() },
        mapping:0,
        range: None,
        counter: None,
        sampled_image: Some(SampledImageView { shape, component_mapping,min_lod_bits, image, owner }),
        generation: 0,
        references: 0,
    })
}
struct BufferView {
    sampled_image: Option<SampledImageView>,
    shape: BufferViewShape,
    mapping:u32,
    range: Option<DescriptorBufferLease>,
    counter: Option<BufferCounterView>,
    generation: u64,
    references: u32,
}
struct BufferCounterView {
    shape: BufferCounterShape,
    range: DescriptorBufferLease,
}
fn release_buffer_view(view: BufferView) {
    if let Some(sampled) = view.sampled_image {
        if sampled.owner != 0 { unsafe { ql_dx12_vk_image_view_destroy(sampled.owner) }; }
        if let Some(image) = sampled.image { native_images::release_initialized_image(image); }
    }
    if let Some(range) = view.range {
        native_resources::release_descriptor_buffer(range);
    }
    if let Some(counter) = view.counter {
        native_resources::release_descriptor_buffer(counter.range);
    }
}
fn prepare_buffer_view(shape:BufferViewShape,device:usize,cookie:u64)->Result<BufferView,i32>{
    prepare_buffer_view_options(shape,0,device,cookie)
}
fn prepare_buffer_view_options(
    mut shape: BufferViewShape,mapping:u32,
    device: usize,
    cookie: u64,
) -> Result<BufferView, i32> {
    let mapping=if mapping==0{DEFAULT_COMPONENT_MAPPING}else{mapping};
    let typed=shape.kind==3 && typed_srv_bytes(shape.format).is_some();
    if !valid_component_mapping(mapping) || (!typed && mapping!=DEFAULT_COMPONENT_MAPPING){return Err(INVALID);}
    let mapping=if typed{mapping}else{0};
    if !shape.valid() {
        return Err(INVALID);
    }
    let null = if shape.kind == 2 {
        shape.address == 0
    } else {
        shape.resource == 0
    };
    let range = if null {
        None
    } else {
        let lease = if shape.kind == 2 {
            native_resources::retain_descriptor_buffer(
                device,
                cookie,
                0,
                0,
                shape.address,
                0,
                shape.bytes,
            )?
        } else {
            native_resources::retain_descriptor_buffer(
                device,
                cookie,
                shape.resource,
                shape.resource_cookie,
                0,
                shape.offset,
                shape.bytes,
            )?
        };
        let info = lease.range();
        let status = if (shape.kind == 4 && info.kind != crate::resources::DEFAULT)
            || (shape.resource_cookie != 0
                && (shape.resource != info.resource
                    || shape.resource_cookie != info.resource_cookie))
        {
            INVALID
        } else {
            unsafe { ql_dx12_native_parent_status(info.adapter) }
        };
        if status < 0 {
            native_resources::release_descriptor_buffer(lease);
            return Err(status);
        }
        shape.resource = info.resource;
        shape.resource_cookie = info.resource_cookie;
        Some(lease)
    };
    Ok(BufferView {
        shape,mapping,
        sampled_image: None,
        range,
        counter: None,
        generation: 0,
        references: 0,
    })
}
fn prepare_counter_buffer_view(shape: BufferViewShape, counter: BufferCounterShape, device: usize, cookie: u64) -> Result<BufferView, i32> {
    if !counter.valid_for(&shape) { return Err(INVALID); }
    let mut view = prepare_buffer_view(shape, device, cookie)?;
    if counter.resource == 0 { return Ok(view); }
    // Counter storage is legal in every heap type; its execution state is
    // checked when a command consumes it, rather than at descriptor creation.
    let range = match native_resources::retain_uav_counter_buffer(device, cookie,
        counter.resource, counter.resource_cookie, counter.offset) {
        Ok(range) => range,
        Err(status) => { release_buffer_view(view); return Err(status); }
    };
    let status = unsafe { ql_dx12_native_parent_status(range.range().adapter) };
    if status < 0 {
        native_resources::release_descriptor_buffer(range);
        release_buffer_view(view);
        return Err(status);
    }
    view.counter = Some(BufferCounterView { shape: counter, range });
    Ok(view)
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_descriptor_create_counter_buffer(
    device: usize, cookie: u64, shape: *const BufferViewShape,
    counter: *const BufferCounterShape, destination: usize,
) -> i32 {
    if shape.is_null() || counter.is_null() { return INVALID; }
    let (shape, counter) = unsafe { (shape.read(), counter.read()) };
    if !shape.valid() || !counter.valid_for(&shape) { return INVALID; }
    unsafe { create_resource_descriptor(device, cookie, ResourceDescriptorShape::CounterBuffer(shape, counter), destination) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_descriptor_create_buffer(
    device: usize,
    cookie: u64,
    shape: *const BufferViewShape,
    destination: usize,
) -> i32 {
    if shape.is_null() {
        return INVALID;
    }
    let shape = unsafe { shape.read() };
    if !shape.valid() {
        return INVALID;
    }
    unsafe { create_resource_descriptor(device, cookie, ResourceDescriptorShape::Buffer(shape,0), destination) }
}
/// Existing v1 buffer-view frames remain byte-for-byte unchanged. Only typed
/// SRV options accept component mappings; omitted internal0 means default.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_descriptor_create_buffer_options(
 device:usize,cookie:u64,shape:*const BufferViewShape,mapping:u32,destination:usize,
)->i32{
 if shape.is_null(){return INVALID;}
 let shape=unsafe{shape.read()};
 if !shape.valid() || (mapping!=0 && !valid_component_mapping(mapping)){return INVALID;}
 unsafe{create_resource_descriptor(device,cookie,ResourceDescriptorShape::Buffer(shape,mapping),destination)}
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_descriptor_create_sampled_image(
    device:usize,cookie:u64,shape:*const SampledImageShape,destination:usize,
)->i32 {
    unsafe{ql_dx12_native_descriptor_create_sampled_image_mapping(device,cookie,shape,DEFAULT_COMPONENT_MAPPING,destination)}
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_descriptor_create_sampled_image_mapping(
    device:usize,cookie:u64,shape:*const SampledImageShape,mapping:u32,destination:usize,
)->i32 {
    unsafe{ql_dx12_native_descriptor_create_sampled_image_options(device,cookie,shape,mapping,0,destination)}
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_descriptor_create_sampled_image_options(
    device:usize,cookie:u64,shape:*const SampledImageShape,mapping:u32,min_lod_bits:u32,destination:usize,
)->i32 {
    if shape.is_null() || !valid_component_mapping(mapping){return INVALID;}
    let Some(min_lod_bits)=normalized_min_lod(min_lod_bits) else{return INVALID;};
    let shape=unsafe{shape.read()};if !shape.valid(){return INVALID;}
    unsafe{create_resource_descriptor(device,cookie,ResourceDescriptorShape::Image(shape,mapping,min_lod_bits),destination)}
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_descriptor_create_storage_image(device:usize,cookie:u64,shape:*const SampledImageShape,destination:usize)->i32{
    if shape.is_null(){return INVALID;}let shape=unsafe{shape.read()};if !shape.valid(){return INVALID;}
    unsafe{create_resource_descriptor(device,cookie,ResourceDescriptorShape::StorageImage(shape),destination)}
}
unsafe fn create_resource_descriptor(device: usize, cookie: u64, shape: ResourceDescriptorShape, destination: usize) -> i32 {
    let reserved = native_objects::with_device_admission(device, cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let (h, slot) = registry.slot(device, cookie, destination).ok_or(INVALID)?;
        let heap = &mut registry.heaps[h];
        if heap.heap_type != HEAP_TYPE_RESOURCE || heap.flags & HEAP_CPU_VISIBLE == 0 {
            return Err(INVALID);
        }
        if heap.operating
            || heap.buffers[slot]
                .as_ref()
                .is_some_and(|v| v.references != 0)
        {
            return Err(BUSY);
        }
        heap.operating = true;
        Ok((h, slot, heap.cookie))
    });
    let (h, slot, heap_cookie) = match reserved {
        Ok(x) => x,
        Err(e) => return e,
    };
    let view = match prepare_resource_view(shape, device, cookie) {
        Ok(v) => v,
        Err(e) => {
            finish_operation(h, heap_cookie);
            return e;
        }
    };
    let status = query_status(device, cookie);
    if status < 0 {
        release_buffer_view(view);
        finish_operation(h, heap_cookie);
        return status;
    }
    let mut candidate = Some(view);
    let result = native_objects::with_device_admission(device, cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let generation = registry.next_generation;
        let next = generation.checked_add(1).ok_or(NO_MEMORY)?;
        let heap = &mut registry.heaps[h];
        assert!(heap.state == State::Live && heap.cookie == heap_cookie && heap.operating);
        let mut view = candidate
            .take()
            .expect("prepared unique descriptor resource owner");
        view.generation = generation;
        let old = heap.buffers[slot].replace(view);
        unsafe {
            (heap.arena.as_ref().unwrap().address as *mut u64)
                .add(slot)
                .write(generation)
        };
        registry.next_generation = next;
        Ok(old)
    });
    let status = match result {
        Ok(old) => {
            if let Some(v) = old {
                release_buffer_view(v);
            }
            0
        }
        Err(e) => e,
    };
    if let Some(v) = candidate {
        release_buffer_view(v);
    }
    finish_operation(h, heap_cookie);
    status
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_descriptor_gpu_start(
    device: usize,
    cookie: u64,
    storage: usize,
    heap_cookie: u64,
    output: *mut u64,
) -> i32 {
    if output.is_null() {
        return INVALID;
    }
    let status = query_status(device, cookie);
    if status < 0 {
        return status;
    }
    let result = native_objects::with_device_admission(device, cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let h = registry
            .heap(device, cookie, storage, heap_cookie)
            .ok_or(INVALID)?;
        let heap = &registry.heaps[h];
        if !matches!(heap.heap_type, HEAP_TYPE_RESOURCE | HEAP_TYPE_SAMPLER)
            || heap.flags & HEAP_SHADER_VISIBLE == 0
            || heap.gpu_start == 0
        {
            return Err(INVALID);
        }
        Ok(heap.gpu_start)
    });
    match result {
        Ok(v) => {
            unsafe { output.write(v) };
            0
        }
        Err(e) => e,
    }
}
/// Atomic resource-descriptor copies retain each source's exact buffer owner.
/// Shader-visible heaps are destinations only; all overlap is rejected before
/// mutation and allocation/owner failure leaves every prior destination intact.
unsafe fn copy_buffer_descriptors(
    device: usize,
    cookie: u64,
    count: usize,
    destinations: *const usize,
    sources: *const usize,
) -> i32 {
    let CopyScratch { mut locations, mut shapes, mut candidates, mut previous } =
        match CopyScratch::<ResourceDescriptorShape, BufferView>::new(count) {
            Ok(scratch) => scratch, Err(status) => return status,
        };
    let mut touched=HeapArray::<bool>::empty();
    let mut cookies=HeapArray::<u64>::empty();
    let validation = native_objects::with_device_admission(device, cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let heaps=if count==0{0}else{registry.heaps.len()};touched=HeapArray::new(heaps)?;cookies=HeapArray::new(heaps)?;
        for i in 0..count {
            let dst = unsafe { destinations.add(i).read() };
            let src = unsafe { sources.add(i).read() };
            let (dh, ds) = registry.slot(device, cookie, dst).ok_or(INVALID)?;
            let (sh, ss) = registry.slot(device, cookie, src).ok_or(INVALID)?;
            for h in [dh, sh] {
                let heap = &registry.heaps[h];
                if heap.heap_type != HEAP_TYPE_RESOURCE || heap.flags & HEAP_CPU_VISIBLE == 0 {
                    return Err(INVALID);
                }
                if heap.operating {
                    return Err(BUSY);
                }
                touched[h] = true;
                cookies[h] = heap.cookie;
            }
            if registry.heaps[sh].flags & HEAP_SHADER_VISIBLE != 0 {
                return Err(INVALID);
            }
            if registry.heaps[dh].buffers[ds]
                .as_ref()
                .is_some_and(|v| v.references != 0)
            {
                return Err(BUSY);
            }
            let source = registry.heaps[sh].buffers[ss].as_ref().ok_or(INVALID)?;
            shapes[i] = source.sampled_image.as_ref().map_or(
                source.counter.as_ref().map_or(ResourceDescriptorShape::Buffer(source.shape,source.mapping),
                    |counter| ResourceDescriptorShape::CounterBuffer(source.shape, counter.shape)),
                |sampled| if source.shape.kind==7{ResourceDescriptorShape::StorageImage(sampled.shape)}else{ResourceDescriptorShape::Image(sampled.shape,sampled.component_mapping,sampled.min_lod_bits)});

            locations[i] = (dh, ds);
        }
        for (h, used) in touched.iter().enumerate() {
            if *used {
                registry.heaps[h].operating = true;
            }
        }
        Ok(())
    });
    if let Err(e) = validation {
        return e;
    }
    let mut status = 0;
    for i in 0..count {
        match prepare_resource_view(shapes[i], device, cookie) {
            Ok(v) => candidates[i] = Some(v),
            Err(e) => {
                status = e;
                break;
            }
        }
    }
    if status >= 0 {
        status = query_status(device, cookie);
    }
    if status >= 0 {
        status = native_objects::with_device_admission(device, cookie, || {
            let registry = unsafe { &mut *REGISTRY.0.get() };
            let start = registry.next_generation;
            let next = start.checked_add(count as u64).ok_or(NO_MEMORY)?;
            for i in 0..count {
                let (h, s) = locations[i];
                let heap = &mut registry.heaps[h];
                assert!(heap.state == State::Live && heap.cookie == cookies[h] && heap.operating);
                let mut view = candidates[i].take().unwrap();
                view.generation = start + i as u64;
                previous[i] = heap.buffers[s].replace(view);
                unsafe {
                    (heap.arena.as_ref().unwrap().address as *mut u64)
                        .add(s)
                        .write(start + i as u64)
                };
            }
            registry.next_generation = next;
            Ok(())
        })
        .map(|_| 0)
        .unwrap_or_else(|e| e);
    }
    for v in previous.iter_mut().chain(candidates.iter_mut()).filter_map(Option::take) {
        release_buffer_view(v);
    }
    with_registry(|registry| {
        for (h, used) in touched.iter().enumerate() {
            if *used {
                assert!(
                    registry.heaps[h].state == State::Live
                        && registry.heaps[h].cookie == cookies[h]
                        && registry.heaps[h].operating
                );
                registry.heaps[h].operating = false;
            }
        }
    });
    status
}
/// An additive exact-size inspection contract is useful to command consumers;
/// it never reveals a raw native pointer or supplies an execution lease.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_buffer_descriptor_shape(
    device: usize,
    cookie: u64,
    address: usize,
    output: *mut BufferViewShape,
    generation: *mut u64,
) -> i32 {
    if output.is_null() || generation.is_null() {
        return INVALID;
    }
    match buffer_descriptor_snapshot(device, cookie, address) {
        Ok((shape, _, g)) => { unsafe { output.write(shape); generation.write(g); } 0 }
        Err(e) => e,
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_buffer_counter_shape(
    device: usize, cookie: u64, address: usize,
    output: *mut BufferCounterShape, generation: *mut u64,
) -> i32 {
    if output.is_null() || generation.is_null() { return INVALID; }
    match buffer_descriptor_snapshot(device, cookie, address) {
        Ok((_, counter, g)) => { unsafe { output.write(counter); generation.write(g); } 0 }
        Err(e) => e,
    }
}
fn buffer_descriptor_snapshot(device: usize, cookie: u64, address: usize) -> Result<(BufferViewShape, BufferCounterShape, u64), i32> {
    let status = query_status(device, cookie);
    if status < 0 {
        return Err(status);
    }
    native_objects::with_device_admission(device, cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let (h, s) = registry.slot(device, cookie, address).ok_or(INVALID)?;
        let heap = &registry.heaps[h];
        if heap.heap_type != HEAP_TYPE_RESOURCE {
            return Err(INVALID);
        }
        if heap.operating {
            return Err(BUSY);
        }
        let view = heap.buffers[s].as_ref().ok_or(INVALID)?;
        if view.sampled_image.is_some() { return Err(INVALID); }
        Ok((view.shape, view.counter.as_ref().map_or(BufferCounterShape::default(), |c| c.shape), view.generation))
    })
}

/// A command binding retains heap identity, not descriptor contents. Slot
/// contents are read only when a submission consumes them, allowing legal
/// descriptor updates between recording/Close and execution or completed replay.
pub struct ShaderHeapLease {
    index: usize,
    cookie: u64,
    device: usize,
    device_cookie: u64,
}
impl ShaderHeapLease {
    /// Observe only the currently used slot; do not retain/freeze its contents
    /// before submission. Descriptor mutation remains ordered by the same lock.
    #[allow(dead_code)]
    pub(crate) unsafe fn slot_names_allocation_locked(&self,handle:u64,offset:u32,allocation:u32,counter_only:bool)->bool{
        let r=unsafe{&*REGISTRY.0.get()};let h=&r.heaps[self.index];
        assert!(h.state==State::Live && h.cookie==self.cookie && h.references!=0);
        if h.heap_type!=HEAP_TYPE_RESOURCE{return false;}
        let Some(bytes)=handle.checked_sub(h.gpu_start)else{return false;};
        if bytes%u64::from(DESCRIPTOR_BYTES)!=0{return false;}
        let Some(slot)=(bytes/u64::from(DESCRIPTOR_BYTES)).checked_add(u64::from(offset))else{return false;};
        if slot>=h.count as u64{return false;}
        let Some(v)=h.buffers[slot as usize].as_ref()else{return false;};
        if counter_only{return v.counter.as_ref().is_some_and(|b|unsafe{b.range.range().names_allocation_locked(allocation)});}
        v.range.as_ref().is_some_and(|b|unsafe{b.range().names_allocation_locked(allocation)}) ||
            v.sampled_image.as_ref().and_then(|s|s.image.as_ref()).is_some_and(|i|unsafe{i.names_allocation_locked(allocation)})
    }

    pub fn same_owner(&self, other: &Self) -> bool {
        self.index == other.index
            && self.cookie == other.cookie
            && self.device == other.device
            && self.device_cookie == other.device_cookie
    }
}
pub fn retain_shader_heap(
    device: usize,
    cookie: u64,
    storage: usize,
    heap_cookie: u64,
) -> Result<(u32, ShaderHeapLease), i32> {
    let status = query_status(device, cookie);
    if status < 0 {
        return Err(status);
    }
    native_objects::with_device_admission(device, cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let h = registry
            .heap(device, cookie, storage, heap_cookie)
            .ok_or(INVALID)?;
        let heap = &mut registry.heaps[h];
        if !matches!(heap.heap_type, HEAP_TYPE_RESOURCE | HEAP_TYPE_SAMPLER)
            || heap.flags & HEAP_SHADER_VISIBLE == 0
            || heap.gpu_start == 0
        {
            return Err(INVALID);
        }
        if heap.references == u32::MAX {
            return Err(BUSY);
        }
        heap.references += 1;
        Ok((heap.heap_type, ShaderHeapLease {
            index: h,
            cookie: heap_cookie,
            device,
            device_cookie: cookie,
        }))
    })
}
pub fn release_shader_heap(lease: ShaderHeapLease) {
    with_registry(|registry| {
        let heap = &mut registry.heaps[lease.index];
        assert!(
            heap.state == State::Live && heap.cookie == lease.cookie && heap.references != 0,
            "command pins exact shader heap generation"
        );
        heap.references -= 1;
    });
}
pub fn clone_shader_heap(lease: &ShaderHeapLease) -> Result<ShaderHeapLease, i32> {
    native_objects::with_device_admission(lease.device, lease.device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let heap = &mut registry.heaps[lease.index];
        if heap.state != State::Live || heap.cookie != lease.cookie {
            return Err(INVALID);
        }
        if heap.references == u32::MAX {
            return Err(BUSY);
        }
        heap.references += 1;
        Ok(ShaderHeapLease {
            index: lease.index,
            cookie: lease.cookie,
            device: lease.device,
            device_cookie: lease.device_cookie,
        })
    })
}
/// Submission-only ownership freezes one used descriptor generation and its
/// buffer identity. No general pointer/GPU address is dereferenced to find it.
pub struct DescriptorSlotLease {
    heap: ShaderHeapLease,
    slot: usize,
    generation: u64,
    pub shape: BufferViewShape,
    pub mapping:u32,
    pub buffer_offset: u64,
    pub counter: BufferCounterShape,
    pub counter_buffer_offset: u64,
}
pub fn retain_shader_slot(
    lease: &ShaderHeapLease,
    handle: u64,
    offset: u32,
    kind: u32,
) -> Result<DescriptorSlotLease, i32> {
    let status = query_status(lease.device, lease.device_cookie);
    if status < 0 {
        return Err(status);
    }
    native_objects::with_device_admission(lease.device, lease.device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let heap = &mut registry.heaps[lease.index];
        if heap.state != State::Live || heap.cookie != lease.cookie || !matches!(kind, 2 | 3 | 4) {
            return Err(INVALID);
        }
        if heap.operating || heap.references == u32::MAX {
            return Err(BUSY);
        }
        let byte_offset = handle.checked_sub(heap.gpu_start).ok_or(INVALID)?;
        if byte_offset % u64::from(DESCRIPTOR_BYTES) != 0 {
            return Err(INVALID);
        }
        let slot = (byte_offset / u64::from(DESCRIPTOR_BYTES))
            .checked_add(u64::from(offset))
            .ok_or(INVALID)?;
        if slot >= heap.count as u64 {
            return Err(INVALID);
        }
        let slot = slot as usize;
        let view = heap.buffers[slot].as_mut().ok_or(INVALID)?;
        if view.shape.kind != kind {
            return Err(INVALID);
        }
        if view.references == u32::MAX {
            return Err(BUSY);
        }
        view.references += 1;
        heap.references += 1;
        Ok(DescriptorSlotLease {
            heap: ShaderHeapLease {
                index: lease.index,
                cookie: lease.cookie,
                device: lease.device,
                device_cookie: lease.device_cookie,
            },
            slot,
            generation: view.generation,
            shape: view.shape,
            mapping:view.mapping,
            buffer_offset: view.range.as_ref().map_or(0, |lease| lease.logical_offset()),
            counter: view.counter.as_ref().map_or(BufferCounterShape::default(), |c| c.shape),
            counter_buffer_offset: view.counter.as_ref().map_or(0, |c| c.range.logical_offset()),
        })
    })
}
/// Submission pins the exact native texture-view or sampler generation. The
/// retained view already owns its image, so no second image reference is needed.
pub struct SampledDescriptorLease {
    heap: ShaderHeapLease,
    slot: usize,
    generation: u64,
    pub owner: usize,
    pub image: Option<SampledImageShape>,
    component_mapping:u32,
    min_lod_bits:u32,
    sampler_metadata:u64,
    image_query:u64,
    temporary_owner:usize,
    current_image:Option<ImageLease>,
}
impl SampledDescriptorLease{
    pub fn binding_metadata(&self)->u64 {
        let Some(shape)=self.image else{return self.sampler_metadata;};
        if shape.resource==0{return 0;}
        let empty=empty_sampled_mips(shape,self.min_lod_bits);
        self.image_query | sampled_reference_metadata(shape.format,shape.dimension) | u64::from(empty) | (u64::from(sampled_out_of_bounds_ones(shape.format,self.component_mapping))<<32)
    }

    pub fn storage_binding_metadata(&self)->u64{
        let Some(shape)=self.image else{return 0;};if shape.resource==0{return 0;}
        self.image_query | (u64::from(sampled_out_of_bounds_ones(shape.format,DEFAULT_COMPONENT_MAPPING))<<32)
    }

    pub fn states_match(&self,required:u32,mut recorded:impl FnMut(u32)->Option<u32>)->Result<bool,i32>{
        with_registry(|registry|{
            let heap=&registry.heaps[self.heap.index];if heap.state!=State::Live || heap.cookie!=self.heap.cookie{return Err(INVALID);}
            let view=heap.buffers[self.slot].as_ref().ok_or(INVALID)?;let sampled=view.sampled_image.as_ref().ok_or(INVALID)?;
            let Some(image)=sampled.image.as_ref() else{return Ok(true);};
            if required==0{return Ok(false);}
            let common_read=!image.is_depth() && required & !native_images::IMAGE_STATE_SHADER_RESOURCE==0;
            let first_layer=if sampled.shape.dimension==VIEW_TEXTURE3D{0}else{sampled.shape.first_layer};let layers=if sampled.shape.dimension==VIEW_TEXTURE3D{1}else{sampled.shape.layers};
            let first_mip=sampled.shape.base_mip.max(f32::from_bits(sampled.min_lod_bits) as u32);
            for layer in first_layer..first_layer+layers{for mip in first_mip..sampled.shape.base_mip+sampled.shape.mip_levels{
                let subresource=(native_images::sampled_view_plane(sampled.shape.format)*image.array_layers()+layer)*image.mip_levels()+mip;let state=recorded(subresource).unwrap_or_else(||unsafe{image.logical_subresource_state_locked(subresource)});
                if !(state & required==required || (state==0 && common_read)){return Ok(false);}
            }}Ok(true)
        })
    }
}
pub fn retain_sampled_slot(lease: &ShaderHeapLease, handle: u64, offset: u32, sampler: bool,shader_shape:u16,comparison:bool,storage:bool,shader_format:u16) -> Result<SampledDescriptorLease, i32> {
    retain_sampled_slot_with_mode(lease,handle,offset,sampler,shader_shape,Some(comparison),storage,shader_format)
}
pub fn retain_sampled_slot_with_mode(lease: &ShaderHeapLease, handle: u64, offset: u32, sampler: bool,shader_shape:u16,comparison:Option<bool>,storage:bool,shader_format:u16) -> Result<SampledDescriptorLease, i32> {
    retain_sampled_slot_with_access_mode(lease,handle,offset,sampler,shader_shape,comparison,storage,shader_format,0)
}
pub fn retain_sampled_slot_with_access_mode(lease:&ShaderHeapLease,handle:u64,offset:u32,sampler:bool,shader_shape:u16,comparison:Option<bool>,storage:bool,shader_format:u16,access:u16)->Result<SampledDescriptorLease,i32>{
    if access!=0 && (!storage || access&0x00ff!=5 || access&!0x0705!=0){return Err(INVALID);}
    let status = query_status(lease.device, lease.device_cookie);
    if status < 0 { return Err(status); }
    let (mut retained,array_image,deferred)=native_objects::with_device_admission(lease.device, lease.device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let heap = &mut registry.heaps[lease.index];
        if heap.state != State::Live || heap.cookie != lease.cookie
            || heap.heap_type != if sampler { HEAP_TYPE_SAMPLER } else { HEAP_TYPE_RESOURCE } { return Err(INVALID); }
        if heap.operating || heap.references == u32::MAX { return Err(BUSY); }
        let byte = handle.checked_sub(heap.gpu_start).ok_or(INVALID)?;
        if byte % u64::from(DESCRIPTOR_BYTES) != 0 { return Err(INVALID); }
        let slot = (byte / u64::from(DESCRIPTOR_BYTES)).checked_add(u64::from(offset)).ok_or(INVALID)?;
        if slot >= heap.count as u64 { return Err(INVALID); }
        let slot = slot as usize;
        let (owner, image, generation,array_image,deferred,component_mapping,min_lod_bits,sampler_metadata,image_query) = if sampler {
            let view = heap.samplers[slot].as_mut().ok_or(INVALID)?;
            // Match the sampler operand class reflected from actual image operations.
            if comparison.is_some_and(|required|(view.shape.filter & 0x80 != 0)!=required) { return Err(NO_INTERFACE); }
            view.references = view.references.checked_add(1).ok_or(BUSY)?;
            (view.owner, None, view.generation,None,false,DEFAULT_COMPONENT_MAPPING,0,sampler_binding_metadata(if view.shape.filter&0x80!=0{view.shape.comparison}else{0},if view.shape.filter&0x40!=0{view.shape.max_anisotropy}else{0},view.shape.lod_bias),0)
        } else {
            let view = heap.buffers[slot].as_mut().ok_or(INVALID)?;
            if view.shape.kind!=if storage{7}else{6}{return Err(INVALID);}
            let image = view.sampled_image.as_ref().ok_or(INVALID)?;
            if let Some(resource)=image.image.as_ref(){unsafe{resource.current_token_locked()}?;}
            if storage && shader_format!=0 {
                let class=match native_images::sampled_scalar_type(image.shape.format){1=>42,2=>43,_=>41};
                if if access&0x00ff==5{shader_format!=class || (access&0x0400!=0 && (!matches!(image.shape.format,42|43) || image.shape.format!=u32::from(shader_format)))}else{u32::from(shader_format)!=image.shape.format}{return Err(NO_INTERFACE);}
            }
            let arrayed=shader_shape&16!=0;
            if shader_shape&64!=0 && image.image.is_some() && (!comparison_view_format(image.shape.format) || image.shape.dimension==VIEW_TEXTURE3D){return Err(NO_INTERFACE);}
            if image.image.as_ref().is_some_and(|i|(i.sample_count()>1)!=(shader_shape&32!=0)){return Err(NO_INTERFACE);}
            if !native_images::supported_sampled_shader_shape(shader_shape) || shader_shape>>8!=native_images::sampled_scalar_type(image.shape.format) || image.shape.dimension!=u32::from(shader_shape&15)+1 || (!arrayed && !(storage && image.shape.dimension==VIEW_TEXTURE3D) && image.shape.layers!=if image.shape.dimension==VIEW_TEXTURECUBE{6}else{1}){return Err(NO_INTERFACE);}
            let comparison_copy=shader_shape&64!=0 && image.image.as_ref().is_some_and(|i|!i.is_depth());
            let array_image=if comparison_copy || (arrayed && image.shape.layers==if image.shape.dimension==VIEW_TEXTURECUBE{6}else{1}){image.image.as_ref().map(|i|(i.adapter(),i.token(),i.is_depth()))}else{None};
            let query=image.image.as_ref().and_then(|resource|{
                let (width,height,depth)=resource.subresource_extent(u64::from(image.shape.base_mip))?;
                image_query_metadata(width,height,if storage && image.shape.dimension==VIEW_TEXTURE3D{image.shape.layers}else{depth},if image.shape.dimension==VIEW_TEXTURE3D{1}else{image.shape.layers},image.shape.mip_levels,resource.sample_count())
            }).unwrap_or(0);
            view.references = view.references.checked_add(1).ok_or(BUSY)?;
            (image.owner, Some(image.shape), view.generation,array_image,image.image.as_ref().is_some_and(ImageLease::logical),image.component_mapping,image.min_lod_bits,0,query)
        };
        heap.references += 1;
        Ok((SampledDescriptorLease {
            heap: ShaderHeapLease { index: lease.index, cookie: lease.cookie, device: lease.device, device_cookie: lease.device_cookie },
            slot, generation, owner, image,component_mapping,min_lod_bits,sampler_metadata,image_query,temporary_owner:0,current_image:None,
        },array_image,deferred))
    })?;
    if !storage && retained.image.is_some_and(|shape|empty_sampled_mips(shape,retained.min_lod_bits)){return Ok(retained);}
    if deferred {
        let shape=retained.image.expect("deferred descriptor retains an image shape");
        let image=match native_images::retain_initialized_image(lease.device,lease.device_cookie,shape.resource,shape.resource_cookie){
            Ok(image)=>image,Err(e)=>{release_sampled_slot(retained);return Err(e);}
        };
        let arrayed=shader_shape&16!=0 && shape.layers==if shape.dimension==VIEW_TEXTURECUBE{6}else{1};
        let kind=if arrayed{if storage{136}else if shape.dimension==VIEW_TEXTURECUBE{64}else{8}}
            else if storage{128|if shape.dimension==VIEW_TEXTURE3D{16}else{0}}
            else if shape.dimension==VIEW_TEXTURE3D{16}else if shape.dimension==VIEW_TEXTURECUBE{if shape.layers==6{32}else{64}}else{4};
        let comparison_copy=shader_shape&64!=0 && !image.is_depth();
        let kind=kind|if comparison_copy{COMPARISON_COPY_VIEW}else{0};
        let format=if comparison_copy || native_images::stencil_sampled_format(shape.format) || native_images::formats::block_format(shape.format).is_some() || image.format()!=shape.format && (!image.is_depth() && native_images::formats::color_typeless(image.format())){shape.format}else{0};
        let mut owner=0;
        let status=unsafe{ql_dx12_native_image_view_create_mapped_mips(image.adapter(),image.token(),shape.first_layer,shape.layers,kind,shape.base_mip,shape.mip_levels,format,retained.component_mapping,retained.min_lod_bits,&mut owner)};
        retained.current_image=Some(image);
        if status<0 || owner==0{release_sampled_slot(retained);return Err(if status<0{status}else{FAIL});}
        retained.temporary_owner=owner;retained.owner=owner;
    }else if let Some((adapter,token,depth))=array_image {
        let shape=retained.image.unwrap();let mut owner=0;
        let arrayed=shader_shape&16!=0;
        let comparison_copy=shader_shape&64!=0 && !depth;
        let flags=if storage{136}else if shape.dimension==VIEW_TEXTURECUBE{if arrayed{64}else{32}}else if arrayed{8}else{4};
        let flags=flags|if comparison_copy{COMPARISON_COPY_VIEW}else{0};
        let format=if native_images::stencil_sampled_format(shape.format) || !depth && (comparison_copy || native_images::formats::block_format(shape.format).is_some() || shape.format!=41 && native_images::formats::texture_color_format(shape.format).is_some()){shape.format}else{0};
        let status=unsafe{ql_dx12_native_image_view_create_mapped_mips(adapter,token,shape.first_layer,shape.layers,flags,shape.base_mip,shape.mip_levels,format,retained.component_mapping,retained.min_lod_bits,&mut owner)};
        if status<0 || owner==0 {release_sampled_slot(retained);return Err(if status<0{status}else{FAIL});}
        retained.temporary_owner=owner;retained.owner=owner;
    }
    Ok(retained)
}
pub fn release_sampled_slot(lease: SampledDescriptorLease) {
    if lease.temporary_owner!=0{unsafe{ql_dx12_vk_image_view_destroy(lease.temporary_owner)};}
    if let Some(image)=lease.current_image{native_images::release_initialized_image(image);}
    with_registry(|registry| {
        let heap = &mut registry.heaps[lease.heap.index];
        assert!(heap.state == State::Live && heap.cookie == lease.heap.cookie && heap.references != 0);
        if lease.image.is_none() {
            let view = heap.samplers[lease.slot].as_mut().expect("submission owns sampler generation");
            assert!(view.generation == lease.generation && view.references != 0);
            view.references -= 1;
        } else {
            let view = heap.buffers[lease.slot].as_mut().expect("submission owns texture generation");
            assert!(view.generation == lease.generation && view.references != 0);
            view.references -= 1;
        }
        heap.references -= 1;
    });
}

/// A fixed-function image clear owns an independent native view and image.
/// CPU descriptor storage may retire immediately after the recorded snapshot.
const IMAGE_VIEW_UINT_CLEAR:u32=256;
pub struct ImageClearLease {view:SampledImageView,remaining_slices:u32,layer_limit:u32,uint_reinterpret:bool,current_image:Option<ImageLease>}
impl ImageClearLease {
    pub fn shape(&self)->SampledImageShape{self.view.shape}
    pub fn owner(&self)->usize{self.view.owner}
    pub fn uint_reinterpret(&self)->bool{self.uint_reinterpret}
    pub fn image(&self)->&ImageLease{self.view.image.as_ref().expect("a clear has a non-null image")}
}
pub fn hydrate_image_clear(lease:&mut ImageClearLease,device:usize,cookie:u64)->Result<(),i32>{
    native_images::resolve_image_token(lease.image())?;
    if !lease.image().logical(){return Ok(());}
    assert!(lease.view.owner==0 && lease.current_image.is_none());
    let shape=lease.shape();let image=native_images::retain_initialized_image(device,cookie,shape.resource,shape.resource_cookie)?;
    let mut owner=0;
    let status=unsafe{ql_dx12_native_image_view_create_typed_mips(image.adapter(),image.token(),shape.first_layer,shape.layers,
        if lease.uint_reinterpret{IMAGE_VIEW_UINT_CLEAR}else{0},shape.base_mip,1,
        if !lease.uint_reinterpret && (!image.is_depth() && native_images::formats::color_typeless(image.format())){shape.format}else{0},&mut owner)};
    if status<0 || owner==0{native_images::release_initialized_image(image);return Err(if status<0{status}else{FAIL});}
    lease.view.owner=owner;lease.current_image=Some(image);Ok(())
}
pub fn clear_image_clear_submission(lease:&mut ImageClearLease){
    if let Some(image)=lease.current_image.take(){
        unsafe{ql_dx12_vk_image_view_destroy(lease.view.owner)};lease.view.owner=0;
        native_images::release_initialized_image(image);
    }
}
pub fn release_image_clear(mut lease:ImageClearLease){
    clear_image_clear_submission(&mut lease);
    if lease.view.owner!=0{unsafe{ql_dx12_vk_image_view_destroy(lease.view.owner);}}
    native_images::release_initialized_image(lease.view.image.expect("owned image clear"));
}
pub fn retain_image_clear_view(bound:&ShaderHeapLease,gpu:u64,cpu:usize,resource:usize,resource_cookie:u64,float_clear:bool)->Result<ImageClearLease,i32>{
    let shape=native_objects::with_device_admission(bound.device,bound.device_cookie,||{
        let r=unsafe{&*REGISTRY.0.get()};let gpu_heap=&r.heaps[bound.index];
        if gpu_heap.state!=State::Live || gpu_heap.cookie!=bound.cookie || gpu_heap.operating{return Err(INVALID);}
        let offset=gpu.checked_sub(gpu_heap.gpu_start).ok_or(INVALID)?;
        if offset%u64::from(DESCRIPTOR_BYTES)!=0 || offset/u64::from(DESCRIPTOR_BYTES)>=gpu_heap.count as u64{return Err(INVALID);}
        let gpu_view=gpu_heap.buffers[(offset/u64::from(DESCRIPTOR_BYTES)) as usize].as_ref().ok_or(INVALID)?;
        let (h,slot)=r.slot(bound.device,bound.device_cookie,cpu).ok_or(INVALID)?;let heap=&r.heaps[h];
        if heap.heap_type!=HEAP_TYPE_RESOURCE || heap.flags!=HEAP_CPU_VISIBLE || heap.operating{return Err(INVALID);}
        let view=heap.buffers[slot].as_ref().ok_or(INVALID)?;
        let shape=view.sampled_image.as_ref().ok_or(INVALID)?.shape;
        if view.shape.kind!=7 || gpu_view.shape!=view.shape || gpu_view.sampled_image.as_ref().is_none_or(|value|value.shape!=shape) || resource==0 || shape.resource!=resource || shape.resource_cookie!=resource_cookie{return Err(INVALID);}
        let format=native_images::formats::color_format(shape.format).ok_or(NO_INTERFACE)?;
        if format.encoding==5 || shape.format==67 || (float_clear && format.scalar!=3){return Err(NO_INTERFACE);}
        Ok((shape,!float_clear && format.scalar==3 && shape.format!=65))
    })?;
    create_image_clear_window(shape.0,bound.device,bound.device_cookie,None,shape.1)
}

// Descriptor validation is performed once. Further windows use the same
// immutable image identity and each own their actual attachment view.
fn create_image_clear_window(mut shape:SampledImageShape,device:usize,cookie:u64,selected_limit:Option<u32>,uint_reinterpret:bool)->Result<ImageClearLease,i32>{
    let image=native_images::retain_recorded_image(device,cookie,shape.resource,shape.resource_cookie)?;
    let layer_limit=selected_limit.unwrap_or_else(||unsafe{ql_dx12_native_image_framebuffer_layer_limit(image.adapter())});
    if layer_limit==0{native_images::release_initialized_image(image);return Err(NO_INTERFACE);}
    let remaining_slices=shape.layers.saturating_sub(layer_limit);shape.layers=shape.layers.min(layer_limit);
    let mut owner=0;
    let status=if image.logical(){0}else{unsafe{ql_dx12_native_image_view_create_typed_mips(image.adapter(),image.token(),shape.first_layer,shape.layers,if uint_reinterpret{IMAGE_VIEW_UINT_CLEAR}else{0},shape.base_mip,1,if !uint_reinterpret && (!image.is_depth() && native_images::formats::color_typeless(image.format())){shape.format}else{0},&mut owner)}};
    if status<0{native_images::release_initialized_image(image);return Err(status);}
    Ok(ImageClearLease{view:SampledImageView{shape,component_mapping:DEFAULT_COMPONENT_MAPPING,min_lod_bits:0,image:Some(image),owner},remaining_slices,layer_limit,uint_reinterpret,current_image:None})
}
pub fn retain_image_clear_next(lease:&ImageClearLease,device:usize,cookie:u64)->Result<Option<ImageClearLease>,i32>{
    if lease.remaining_slices==0{return Ok(None);}
    let mut shape=lease.shape();shape.first_layer+=shape.layers;shape.layers=lease.remaining_slices;
    create_image_clear_window(shape,device,cookie,Some(lease.layer_limit),lease.uint_reinterpret).map(Some)
}

/// Fixed-function clears snapshot the CPU descriptor at recording. Pin that
/// view until an independent destination writer owns the exact resource range.
pub fn retain_buffer_clear_view(
    bound: &ShaderHeapLease,
    gpu: u64,
    cpu: usize,
    resource: usize,
    resource_cookie: u64,
    float_clear: bool,
) -> Result<DescriptorSlotLease, i32> {
    native_objects::with_device_admission(bound.device, bound.device_cookie, || {
        let r = unsafe { &mut *REGISTRY.0.get() };
        let gpu_heap = &r.heaps[bound.index];
        if gpu_heap.state != State::Live || gpu_heap.cookie != bound.cookie || gpu_heap.operating {
            return Err(INVALID);
        }
        let offset = gpu.checked_sub(gpu_heap.gpu_start).ok_or(INVALID)?;
        if offset % u64::from(DESCRIPTOR_BYTES) != 0
            || offset / u64::from(DESCRIPTOR_BYTES) >= gpu_heap.count as u64
        {
            return Err(INVALID);
        }
        let gpu_view = gpu_heap.buffers[(offset / u64::from(DESCRIPTOR_BYTES)) as usize]
            .as_ref()
            .ok_or(INVALID)?;
        let gpu_shape = gpu_view.shape;
        let gpu_counter = gpu_view.counter.as_ref().map_or(BufferCounterShape::default(), |c| c.shape);
        let (h, slot) = r
            .slot(bound.device, bound.device_cookie, cpu)
            .ok_or(INVALID)?;
        let heap = &mut r.heaps[h];
        if heap.heap_type != HEAP_TYPE_RESOURCE || heap.flags != HEAP_CPU_VISIBLE || heap.operating
        {
            return Err(INVALID);
        }
        let view = heap.buffers[slot].as_mut().ok_or(INVALID)?;
        if view.shape != gpu_shape
            || view.counter.as_ref().map_or(BufferCounterShape::default(), |c| c.shape) != gpu_counter
            || view.shape.kind != 4
            || (float_clear && !native_images::formats::buffer_float_clear_format(view.shape.format))
            || view.shape.resource != resource
            || view.shape.resource_cookie != resource_cookie
            || resource == 0
        {
            return Err(INVALID);
        }
        let references = heap.references.checked_add(1).ok_or(BUSY)?;
        view.references = view.references.checked_add(1).ok_or(BUSY)?;
        heap.references = references;
        Ok(DescriptorSlotLease {
            heap: ShaderHeapLease {
                index: h,
                cookie: heap.cookie,
                device: bound.device,
                device_cookie: bound.device_cookie,
            },
            slot,
            generation: view.generation,
            shape: view.shape,
            mapping:view.mapping,
            buffer_offset: view.range.as_ref().map_or(0, |lease| lease.logical_offset()),
            counter: view.counter.as_ref().map_or(BufferCounterShape::default(), |c| c.shape),
            counter_buffer_offset: view.counter.as_ref().map_or(0, |c| c.range.logical_offset()),
        })
    })
}

pub fn release_shader_slot(lease: DescriptorSlotLease) {
    with_registry(|registry| {
        let heap = &mut registry.heaps[lease.heap.index];
        assert!(
            heap.state == State::Live && heap.cookie == lease.heap.cookie && heap.references != 0
        );
        let view = heap.buffers[lease.slot]
            .as_mut()
            .expect("submission keeps descriptor slot initialized");
        assert!(
            view.generation == lease.generation && view.references != 0,
            "submission pins exact descriptor generation"
        );
        view.references -= 1;
        heap.references -= 1;
    });
}

/// Copied only while an existing heap owner pins this identity. This is not an
/// ownership reference until retain_shader_heap_identity succeeds.
#[derive(Clone, Copy)]
pub struct ShaderHeapIdentity {
    index: usize,
    cookie: u64,
    device: usize,
    device_cookie: u64,
}
impl ShaderHeapLease {
    /// The caller holds the common native policy lock and this live heap lease.
    pub unsafe fn caller_identity_locked(&self)->(usize,u64){
        let r=unsafe{&*REGISTRY.0.get()};(r.heaps[self.index].storage,self.cookie)
    }
    pub fn identity(&self) -> ShaderHeapIdentity {
        ShaderHeapIdentity {
            index: self.index,
            cookie: self.cookie,
            device: self.device,
            device_cookie: self.device_cookie,
        }
    }
    /// Caller holds the common native policy lock; no nested owner operation.
    pub unsafe fn contains_locked(&self, handle: u64, offset: u32) -> bool {
        let registry = unsafe { &*REGISTRY.0.get() };
        let heap = &registry.heaps[self.index];
        if heap.state != State::Live || heap.cookie != self.cookie {
            return false;
        }
        let Some(bytes) = handle.checked_sub(heap.gpu_start) else {
            return false;
        };
        bytes % u64::from(DESCRIPTOR_BYTES) == 0
            && (bytes / u64::from(DESCRIPTOR_BYTES))
                .checked_add(u64::from(offset))
                .is_some_and(|slot| slot < heap.count as u64)
    }
}
pub fn retain_shader_heap_identity(identity: ShaderHeapIdentity) -> Result<ShaderHeapLease, i32> {
    let status = query_status(identity.device, identity.device_cookie);
    if status < 0 {
        return Err(status);
    }
    native_objects::with_device_admission(identity.device, identity.device_cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let heap = &mut registry.heaps[identity.index];
        if heap.state != State::Live
            || heap.cookie != identity.cookie
            || heap.device != identity.device
            || heap.device_cookie != identity.device_cookie
            || !matches!(heap.heap_type, HEAP_TYPE_RESOURCE | HEAP_TYPE_SAMPLER)
            || heap.flags & HEAP_SHADER_VISIBLE == 0
        {
            return Err(INVALID);
        }
        if heap.references == u32::MAX {
            return Err(BUSY);
        }
        heap.references += 1;
        Ok(ShaderHeapLease {
            index: identity.index,
            cookie: identity.cookie,
            device: identity.device,
            device_cookie: identity.device_cookie,
        })
    })
}

// Genuine sampler descriptors are additive; no private ABI1 record changes.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SamplerShape {
    pub filter: u32,
    pub address_u: u32,
    pub address_v: u32,
    pub address_w: u32,
    pub lod_bias: u32,
    pub max_anisotropy: u32,
    pub comparison: u32,
    pub border_r: u32,
    pub border_g: u32,
    pub border_b: u32,
    pub border_a: u32,
    pub min_lod: u32,
    pub max_lod: u32,
}
pub fn visit_sampler(mut f: impl FnMut(&str, &str, usize)) {
    f("filter", "u32", core::mem::offset_of!(SamplerShape, filter));
    f(
        "address_u",
        "u32",
        core::mem::offset_of!(SamplerShape, address_u),
    );
    f(
        "address_v",
        "u32",
        core::mem::offset_of!(SamplerShape, address_v),
    );
    f(
        "address_w",
        "u32",
        core::mem::offset_of!(SamplerShape, address_w),
    );
    f(
        "lod_bias",
        "u32",
        core::mem::offset_of!(SamplerShape, lod_bias),
    );
    f(
        "max_anisotropy",
        "u32",
        core::mem::offset_of!(SamplerShape, max_anisotropy),
    );
    f(
        "comparison",
        "u32",
        core::mem::offset_of!(SamplerShape, comparison),
    );
    f(
        "border_r",
        "u32",
        core::mem::offset_of!(SamplerShape, border_r),
    );
    f(
        "border_g",
        "u32",
        core::mem::offset_of!(SamplerShape, border_g),
    );
    f(
        "border_b",
        "u32",
        core::mem::offset_of!(SamplerShape, border_b),
    );
    f(
        "border_a",
        "u32",
        core::mem::offset_of!(SamplerShape, border_a),
    );
    f(
        "min_lod",
        "u32",
        core::mem::offset_of!(SamplerShape, min_lod),
    );
    f(
        "max_lod",
        "u32",
        core::mem::offset_of!(SamplerShape, max_lod),
    );
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SamplerPlan {
    pub min_linear: u32,
    pub mag_linear: u32,
    pub mip_linear: u32,
    pub address_u: u32,
    pub address_v: u32,
    pub address_w: u32,
    pub lod_bias: u32,
    pub max_anisotropy: u32,
    pub comparison: u32,
    pub compare_enable: u32,
    pub min_lod: u32,
    pub max_lod: u32,
    pub border: u32,
}
pub fn visit_sampler_plan(mut f: impl FnMut(&str, &str, usize)) {
    f(
        "min_linear",
        "u32",
        core::mem::offset_of!(SamplerPlan, min_linear),
    );
    f(
        "mag_linear",
        "u32",
        core::mem::offset_of!(SamplerPlan, mag_linear),
    );
    f(
        "mip_linear",
        "u32",
        core::mem::offset_of!(SamplerPlan, mip_linear),
    );
    f(
        "address_u",
        "u32",
        core::mem::offset_of!(SamplerPlan, address_u),
    );
    f(
        "address_v",
        "u32",
        core::mem::offset_of!(SamplerPlan, address_v),
    );
    f(
        "address_w",
        "u32",
        core::mem::offset_of!(SamplerPlan, address_w),
    );
    f(
        "lod_bias",
        "u32",
        core::mem::offset_of!(SamplerPlan, lod_bias),
    );
    f(
        "max_anisotropy",
        "u32",
        core::mem::offset_of!(SamplerPlan, max_anisotropy),
    );
    f(
        "comparison",
        "u32",
        core::mem::offset_of!(SamplerPlan, comparison),
    );
    f(
        "compare_enable",
        "u32",
        core::mem::offset_of!(SamplerPlan, compare_enable),
    );
    f(
        "min_lod",
        "u32",
        core::mem::offset_of!(SamplerPlan, min_lod),
    );
    f(
        "max_lod",
        "u32",
        core::mem::offset_of!(SamplerPlan, max_lod),
    );
    f("border", "u32", core::mem::offset_of!(SamplerPlan, border));
}

impl SamplerShape {
    fn plan(&self) -> Result<SamplerPlan, i32> { self.plan_with_custom(false) }
    fn plan_with_custom(&self, allow_custom:bool) -> Result<SamplerPlan, i32> {
        const UNSUPPORTED: i32 = 0x8000_4002u32 as i32;
        if self.filter & !0x1d5 != 0
            || [self.address_u, self.address_v, self.address_w]
                .iter()
                .any(|v| !(1..=5).contains(v))
        {
            return Err(INVALID);
        }
        let anisotropic = self.filter & 0x40 != 0;
        if anisotropic && ((self.filter & 0x15) != 0x15 || !(1..=16).contains(&self.max_anisotropy))
        {
            return Err(INVALID);
        }
        let reduction = (self.filter >> 7) & 3;
        if reduction >= 2 {
            return Err(UNSUPPORTED);
        }
        let compare = reduction == 1;
        if compare && !(1..=8).contains(&self.comparison) {
            return Err(INVALID);
        }
        let bias = f32::from_bits(self.lod_bias);
        let min = f32::from_bits(self.min_lod);
        let max = f32::from_bits(self.max_lod);
        if !bias.is_finite() || !min.is_finite() || !max.is_finite() || min > max {
            return Err(INVALID);
        }
        let mut border = 0;
        if [self.address_u, self.address_v, self.address_w].contains(&4) {
            let values =
                [self.border_r, self.border_g, self.border_b, self.border_a].map(f32::from_bits);
            border = if values == [0.0, 0.0, 0.0, 0.0] {
                0
            } else if values == [0.0, 0.0, 0.0, 1.0] {
                1
            } else if values == [1.0, 1.0, 1.0, 1.0] {
                2
            } else if allow_custom {
                if values.iter().any(|v|!v.is_finite() || !(0.0..=1.0).contains(v)){return Err(INVALID);}
                3
            } else {
                return Err(UNSUPPORTED);
            };
        }
        Ok(SamplerPlan {
            min_linear: u32::from(self.filter & 0x10 != 0),
            mag_linear: u32::from(self.filter & 4 != 0),
            mip_linear: u32::from(self.filter & 1 != 0),
            address_u: self.address_u,
            address_v: self.address_v,
            address_w: self.address_w,
            lod_bias: self.lod_bias,
            max_anisotropy: if anisotropic { self.max_anisotropy } else { 0 },
            comparison: if compare { self.comparison } else { 8 },
            compare_enable: u32::from(compare),
            min_lod: self.min_lod,
            max_lod: self.max_lod,
            border,
        })
    }
}
struct SamplerView {
    owner: usize,
    shape: SamplerShape,
    generation: u64,
    references: u32,
}
unsafe extern "C" {
    fn ql_dx12_native_sampler_create_color(
        adapter: usize, plan: *const SamplerPlan, color:*const [u32;4], output: *mut usize,
    ) -> i32;
    fn ql_dx12_sampler_destroy(owner: usize);
}
fn release_sampler_view(view: SamplerView) {
    unsafe {
        ql_dx12_sampler_destroy(view.owner);
    }
}
fn prepare_sampler_view(
    shape: SamplerShape,
    device: usize,
    cookie: u64,
) -> Result<SamplerView, i32> {
    let plan = shape.plan_with_custom(true)?;
    let lease = native_objects::retain_device_query(device, cookie)?;
    let mut owner = 0;
    let color=[shape.border_r,shape.border_g,shape.border_b,shape.border_a];
    let status = unsafe { ql_dx12_native_sampler_create_color(lease.adapter(), &plan, &color, &mut owner) };
    native_objects::release_device_query(lease);
    if status < 0 {
        return Err(status);
    }
    if owner == 0 {
        return Err(FAIL);
    }
    Ok(SamplerView {
        owner,
        shape,
        generation: 0,
        references: 0,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_descriptor_create_sampler(
    device: usize,
    cookie: u64,
    shape: *const SamplerShape,
    destination: usize,
) -> i32 {
    if shape.is_null() {
        return INVALID;
    }
    let shape = unsafe { shape.read() };
    if let Err(e) = shape.plan_with_custom(true) {
        return e;
    }
    let reserved = native_objects::with_device_admission(device, cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let (h, slot) = registry.slot(device, cookie, destination).ok_or(INVALID)?;
        let heap = &mut registry.heaps[h];
        if heap.heap_type != HEAP_TYPE_SAMPLER || heap.flags & HEAP_CPU_VISIBLE == 0 {
            return Err(INVALID);
        }
        if heap.operating
            || heap.samplers[slot]
                .as_ref()
                .is_some_and(|v| v.references != 0)
        {
            return Err(BUSY);
        }
        heap.operating = true;
        Ok((h, slot, heap.cookie))
    });
    let (h, slot, heap_cookie) = match reserved {
        Ok(x) => x,
        Err(e) => return e,
    };
    let view = match prepare_sampler_view(shape, device, cookie) {
        Ok(v) => v,
        Err(e) => {
            finish_operation(h, heap_cookie);
            return e;
        }
    };
    let status = query_status(device, cookie);
    if status < 0 {
        release_sampler_view(view);
        finish_operation(h, heap_cookie);
        return status;
    }
    let mut candidate = Some(view);
    let result = native_objects::with_device_admission(device, cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let generation = registry.next_generation;
        let next = generation.checked_add(1).ok_or(NO_MEMORY)?;
        let heap = &mut registry.heaps[h];
        assert!(heap.state == State::Live && heap.cookie == heap_cookie && heap.operating);
        let mut view = candidate
            .take()
            .expect("prepared unique descriptor resource owner");
        view.generation = generation;
        let old = heap.samplers[slot].replace(view);
        unsafe {
            (heap.arena.as_ref().unwrap().address as *mut u64)
                .add(slot)
                .write(generation)
        };
        registry.next_generation = next;
        Ok(old)
    });
    let status = match result {
        Ok(old) => {
            if let Some(v) = old {
                release_sampler_view(v);
            }
            0
        }
        Err(e) => e,
    };
    if let Some(v) = candidate {
        release_sampler_view(v);
    }
    finish_operation(h, heap_cookie);
    status
}

unsafe fn copy_sampler_descriptors(
    device: usize,
    cookie: u64,
    count: usize,
    destinations: *const usize,
    sources: *const usize,
) -> i32 {
    let CopyScratch { mut locations, mut shapes, mut candidates, mut previous } =
        match CopyScratch::<SamplerShape, SamplerView>::new(count) {
            Ok(scratch) => scratch, Err(status) => return status,
        };
    let mut touched=HeapArray::<bool>::empty();
    let mut cookies=HeapArray::<u64>::empty();
    let validation = native_objects::with_device_admission(device, cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let heaps=if count==0{0}else{registry.heaps.len()};touched=HeapArray::new(heaps)?;cookies=HeapArray::new(heaps)?;
        for i in 0..count {
            let dst = unsafe { destinations.add(i).read() };
            let src = unsafe { sources.add(i).read() };
            let (dh, ds) = registry.slot(device, cookie, dst).ok_or(INVALID)?;
            let (sh, ss) = registry.slot(device, cookie, src).ok_or(INVALID)?;
            for h in [dh, sh] {
                let heap = &registry.heaps[h];
                if heap.heap_type != HEAP_TYPE_SAMPLER || heap.flags & HEAP_CPU_VISIBLE == 0 {
                    return Err(INVALID);
                }
                if heap.operating {
                    return Err(BUSY);
                }
                touched[h] = true;
                cookies[h] = heap.cookie;
            }
            if registry.heaps[sh].flags & HEAP_SHADER_VISIBLE != 0 {
                return Err(INVALID);
            }
            if registry.heaps[dh].samplers[ds]
                .as_ref()
                .is_some_and(|v| v.references != 0)
            {
                return Err(BUSY);
            }
            shapes[i] = registry.heaps[sh].samplers[ss]
                .as_ref()
                .ok_or(INVALID)?
                .shape;
            locations[i] = (dh, ds);
        }
        for (h, used) in touched.iter().enumerate() {
            if *used {
                registry.heaps[h].operating = true;
            }
        }
        Ok(())
    });
    if let Err(e) = validation {
        return e;
    }
    let mut status = 0;
    for i in 0..count {
        match prepare_sampler_view(shapes[i], device, cookie) {
            Ok(v) => candidates[i] = Some(v),
            Err(e) => {
                status = e;
                break;
            }
        }
    }
    if status >= 0 {
        status = query_status(device, cookie);
    }
    if status >= 0 {
        status = native_objects::with_device_admission(device, cookie, || {
            let registry = unsafe { &mut *REGISTRY.0.get() };
            let start = registry.next_generation;
            let next = start.checked_add(count as u64).ok_or(NO_MEMORY)?;
            for i in 0..count {
                let (h, s) = locations[i];
                let heap = &mut registry.heaps[h];
                assert!(heap.state == State::Live && heap.cookie == cookies[h] && heap.operating);
                let mut view = candidates[i].take().unwrap();
                view.generation = start + i as u64;
                previous[i] = heap.samplers[s].replace(view);
                unsafe {
                    (heap.arena.as_ref().unwrap().address as *mut u64)
                        .add(s)
                        .write(start + i as u64)
                };
            }
            registry.next_generation = next;
            Ok(())
        })
        .map(|_| 0)
        .unwrap_or_else(|e| e);
    }
    for v in previous.iter_mut().chain(candidates.iter_mut()).filter_map(Option::take) {
        release_sampler_view(v);
    }
    with_registry(|registry| {
        for (h, used) in touched.iter().enumerate() {
            if *used {
                assert!(
                    registry.heaps[h].state == State::Live
                        && registry.heaps[h].cookie == cookies[h]
                        && registry.heaps[h].operating
                );
                registry.heaps[h].operating = false;
            }
        }
    });
    status
}
/// An additive exact-size inspection contract is useful to command consumers;
/// it never reveals a raw native pointer or supplies an execution lease.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_sampler_descriptor_shape(
    device: usize,
    cookie: u64,
    address: usize,
    output: *mut SamplerShape,
    generation: *mut u64,
) -> i32 {
    if output.is_null() || generation.is_null() {
        return INVALID;
    }
    let status = query_status(device, cookie);
    if status < 0 {
        return status;
    }
    let result = native_objects::with_device_admission(device, cookie, || {
        let registry = unsafe { &mut *REGISTRY.0.get() };
        let (h, s) = registry.slot(device, cookie, address).ok_or(INVALID)?;
        let heap = &registry.heaps[h];
        if heap.heap_type != HEAP_TYPE_SAMPLER {
            return Err(INVALID);
        }
        if heap.operating {
            return Err(BUSY);
        }
        let view = heap.samplers[s].as_ref().ok_or(INVALID)?;
        Ok((view.shape, view.generation))
    });
    match result {
        Ok((shape, g)) => {
            unsafe {
                output.write(shape);
                generation.write(g)
            };
            0
        }
        Err(e) => e,
    }
}

/// Reuse the normal sampler semantics when normalizing an immutable root sampler.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_sampler_normalize(shape:*const SamplerShape,output:*mut SamplerPlan)->i32{
 if shape.is_null()||output.is_null(){return INVALID;}
 match unsafe{shape.read()}.plan(){Ok(plan)=>{unsafe{output.write(plan)};0},Err(e)=>e}
}

#[cfg(test)]
mod typed_uav_vector_tests {
 use super::*;
 #[test]fn vector_uav_views_keep_texel_alignment_and_reject_invalid_kinds(){
  for (format,bytes) in [(2,16),(3,16),(4,16),(16,8),(17,8),(18,8)] {
   let mut v=BufferViewShape{kind:4,resource:32,resource_cookie:17,format,offset:3*bytes,bytes:5*bytes,..BufferViewShape::default()};
   assert!(v.valid());v.offset+=4;assert!(!v.valid());v.offset-=4;v.bytes-=4;assert!(!v.valid());v.bytes+=4;v.kind=3;assert!(v.valid());v.kind=2;assert!(!v.valid());
  }
  assert!(typed_buffer_bytes(6).is_none());assert!(typed_buffer_bytes(39).is_none());
 }
}

#[cfg(test)]
mod uav_counter_tests {
    use super::*;
    #[test]
    fn counters_require_structured_nonnull_uavs_and_application_placement() {
        let view = BufferViewShape { kind: 4, resource: 32, resource_cookie: 17, bytes: 64, stride: 16, ..BufferViewShape::default() };
        let counter = BufferCounterShape { resource: 48, resource_cookie: 19, offset: 4096 };
        assert!(counter.valid_for(&view));
        assert!(BufferCounterShape { resource: 32, resource_cookie: 17, offset: 0 }.valid_for(&view));
        for offset in [4, 4095, 4097, u64::MAX] { assert!(!BufferCounterShape { offset, ..counter }.valid_for(&view)); }
        for invalid in [BufferViewShape { kind: 3, ..view }, BufferViewShape { resource: 0, resource_cookie: 0, ..view }, BufferViewShape { format: 42, stride: 0, ..view }, BufferViewShape { format: 39, flags: 1, stride: 0, ..view }] {
            assert!(invalid.valid()); assert!(!counter.valid_for(&invalid));
        }
        assert!(!BufferCounterShape { resource_cookie: 0, ..counter }.valid_for(&view));
    }
    #[test]
    fn absent_counter_has_no_offset_and_preserves_original_buffer_view_abi() {
        let null = BufferViewShape { kind: 4, bytes: 64, stride: 16, ..BufferViewShape::default() };
        assert!(BufferCounterShape::default().valid_for(&null));
        assert!(!BufferCounterShape { offset: 4096, ..BufferCounterShape::default() }.valid_for(&null));
        assert!(!BufferCounterShape { resource_cookie: 19, ..BufferCounterShape::default() }.valid_for(&null));
        assert_eq!(core::mem::size_of::<BufferViewShape>(), 56);
        assert_eq!(core::mem::size_of::<BufferCounterShape>(), 24);
    }
}

#[cfg(test)]
mod packed_uav_clear_tests {
 use super::*;
 #[test]fn uint_patterns_preserve_channel_low_bits_in_physical_order(){
  let values=[0x11223344,0x55667788,0x99aabbcc,0xddeeff00];
  assert_eq!(typed_buffer_clear_bits(30,values),Some([0x00cc8844,0,0,0]));
  assert_eq!(typed_buffer_clear_bits(12,values),Some([0x77883344,0xff00bbcc,0,0]));
  assert_eq!(typed_buffer_clear_bits(62,values),Some([0x44,0,0,0]));
  assert_eq!(typed_buffer_clear_bits(57,values),Some([0x3344,0,0,0]));
  assert_eq!(typed_buffer_clear_bits(25,[0x401,0x802,0xc03,0x47]),Some([0xc0300801,0,0,0]));
  assert_eq!(typed_buffer_clear_bits(26,[0x801,0x1002,0x403,0xffffffff]),Some([0x00c01001,0,0,0]));
  assert_eq!(typed_buffer_clear_bits(2,values),Some(values));
  assert!(typed_buffer_clear_bits(29,values).is_none());assert!(typed_buffer_clear_bits(87,values).is_none());assert!(typed_buffer_clear_bits(67,values).is_none());
 }
 #[test]fn narrow_typed_views_own_texel_aligned_byte_spans(){
  for (format,bytes) in [(62,1),(57,2),(30,4),(12,8),(3,16)] {
   let v=BufferViewShape{kind:4,resource:32,resource_cookie:17,format,offset:3*bytes,bytes:17*bytes,..BufferViewShape::default()};assert!(v.valid());
  }
  let allowed=native_images::formats::COLOR_FORMATS.iter().filter(|f|typed_buffer_bytes(f.dxgi).is_some()).count();assert_eq!(allowed,39);
 }
}

#[cfg(test)]
mod min_lod_tests {
    use super::*;
    #[test]fn empty_logical_clamps_do_not_need_a_physical_image_view(){
        let shape=SampledImageShape{base_mip:2,mip_levels:3,..SampledImageShape::default()};
        for value in [0f32,2.5,4.0]{assert!(!empty_sampled_mips(shape,value.to_bits()));}
        for value in [4.00390625f32,8.0,f32::MAX]{let logical=value.to_bits();assert!(empty_sampled_mips(shape,logical));assert_eq!(f32::from_bits(logical),value);}
    }
    #[test]fn packed_image_queries_keep_view_facts_and_existing_default_bits_disjoint(){
        for (w,h,d,l,m,s) in [(1,1,1,1,1,1),(16384,16384,1,2048,15,64),(2048,2048,2048,1,12,1),(64,64,1,12,7,4),(8,4,2,3,4,2)]{
            let bits=image_query_metadata(w,h,d,l,m,s).unwrap();
            assert_eq!((((bits>>1)&0x3fff)+1,((bits>>15)&0x3fff)+1,((bits>>36)&0x7ff)+1,((bits>>47)&0x7ff)+1,((bits>>58)&15)+1,1u64<<((bits>>29)&7)),(u64::from(w),u64::from(h),u64::from(d),u64::from(l),u64::from(m),u64::from(s)));
            assert_eq!(bits&0x0000000f00000001,0);assert_eq!(bits>>63,1);assert_eq!(bits&(1u64<<62),0);
        }
        for args in [(0,1,1,1,1,1),(16385,1,1,1,1,1),(1,16385,1,1,1,1),(1,1,2049,1,1,1),(1,1,1,2049,1,1),(1,1,1,1,0,1),(1,1,1,1,16,1),(1,1,1,1,1,0),(1,1,1,1,1,3),(1,1,1,1,1,128)]{assert!(image_query_metadata(args.0,args.1,args.2,args.3,args.4,args.5).is_none());}
    }

    #[test]fn empty_reads_preserve_missing_alpha_and_component_mapping(){
        for f in native_images::formats::COLOR_FORMATS.iter().chain(native_images::formats::RGB32_FORMATS){assert_eq!(sampled_out_of_bounds_ones(f.dxgi,DEFAULT_COMPONENT_MAPPING),if f.channels<4 && f.dxgi!=65{8}else{0});}
        for f in native_images::formats::BLOCK_FORMATS{assert_eq!(sampled_out_of_bounds_ones(f.dxgi,DEFAULT_COMPONENT_MAPPING),if matches!(f.dxgi,80|81|83|84|95|96){8}else{0});}
        for format in [28,41,42,43,65,6,7,8,80,83,95]{
            for source in 0..6 {let mapping=0x1000|source|(source<<3)|(source<<6)|(source<<9);assert_eq!(sampled_out_of_bounds_ones(format,mapping),if source==5 || source==3&&matches!(format,41|42|43|6|7|8|80|83|95){15}else{0});}
        }
    }

    #[test]fn mip_clamp_keeps_resource_coordinates_and_eight_fractional_bits(){
        for (input,expected) in [(0.0f32,0.0f32),(-0.0,0.0),(1.0/1024.0,0.0),(1.0/512.0,1.0/256.0),(1.25,1.25),(65536.0,65536.0),(f32::MAX,f32::MAX)]{
            assert_eq!(normalized_min_lod(input.to_bits()),Some(expected.to_bits()));
        }
    }
    #[test]fn malformed_clamps_cannot_enter_native_view_construction(){
        for input in [-1.0f32,f32::NAN,f32::INFINITY,f32::NEG_INFINITY]{assert!(normalized_min_lod(input.to_bits()).is_none());}
    }
}

#[cfg(test)] mod comparison_reference_metadata_tests {
 use super::*;
 #[test]fn normalized_reference_precision_uses_only_unused_nonvolume_depth_bits(){
  for dimension in[VIEW_TEXTURE1D,VIEW_TEXTURE2D,VIEW_TEXTURECUBE]{
   assert_eq!(sampled_reference_metadata(56,dimension),1u64<<36);
   assert_eq!(sampled_reference_metadata(46,dimension),2u64<<36);
   for format in[21,41,54,28]{assert_eq!(sampled_reference_metadata(format,dimension),0);}
  }
  for format in[56,46]{assert_eq!(sampled_reference_metadata(format,VIEW_TEXTURE3D),0);}
 }
}

#[cfg(test)]mod dynamic_border_tests{
 use super::*;
 #[test]fn dynamic_colors_preserve_static_sampler_frame(){
  assert_eq!(core::mem::size_of::<SamplerShape>(),52);assert_eq!(core::mem::size_of::<SamplerPlan>(),52);
  let mut s=SamplerShape{address_u:4,address_v:3,address_w:3,max_lod:16f32.to_bits(),border_r:0.125f32.to_bits(),border_g:0.375f32.to_bits(),border_b:0.625f32.to_bits(),border_a:0.875f32.to_bits(),..SamplerShape::default()};
  assert_eq!(s.plan_with_custom(true).unwrap().border,3);assert_eq!(s.plan().err(),Some(0x80004002u32 as i32));
  for bits in [f32::NAN.to_bits(),(-0.25f32).to_bits(),1.25f32.to_bits()]{s.border_r=bits;assert_eq!(s.plan_with_custom(true).err(),Some(INVALID));}
  s.address_u=3;assert_eq!(s.plan_with_custom(true).unwrap().border,0);
 }
}
