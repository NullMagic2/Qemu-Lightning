//! Module: lightning.direct3d12_umd.native_residency
//! Purpose: Pin exact heap allocation owners through genuine residency callbacks.
//! Created: 2026-11-20
//! Architecture: Runtime callbacks stay in C. Rust owns typed leases and stale-token rejection.
use crate::{native_descriptors, native_images, native_objects, native_queries, native_resources};
use core::cell::UnsafeCell;

const INVALID: i32 = 0x8007_0057u32 as i32;
const NO_MEMORY: i32 = 0x8007_000Eu32 as i32;
enum Lease {
    Buffer(native_resources::ResidencyLease),
    Image(native_images::ResidencyLease),
    Descriptors(native_descriptors::ShaderHeapLease),
    Query(native_queries::QueryLease),
}
impl Lease {
    fn allocation(&self) -> u32 {
        match self {
            Self::Buffer(lease) => lease.allocation,
            Self::Image(lease) => lease.allocation,
            Self::Descriptors(_) | Self::Query(_) => 0,
        }
    }
    fn release(self) {
        match self {
            Self::Buffer(lease) => native_resources::release_residency(lease),
            Self::Image(lease) => native_images::release_residency(lease),
            Self::Descriptors(lease) => native_descriptors::release_shader_heap(lease),
            Self::Query(lease) => native_queries::release_query(lease),
        }
    }
}
struct Pin {
    token: u64,
    next: usize,
    lease: Lease,
}
struct Registry {
    head: usize,
    next: u64,
}
struct Shared(UnsafeCell<Registry>);
// Every registry operation uses the same short native policy lock.
unsafe impl Sync for Shared {}
static REGISTRY: Shared = Shared(UnsafeCell::new(Registry {
    head: 0,
    next: 1,
}));
unsafe extern "C" {
    fn ql_dx12_policy_lock();
    fn ql_dx12_policy_unlock();
    fn ql_dx12_native_recording_allocate(bytes: usize) -> *mut core::ffi::c_void;
    fn ql_dx12_native_recording_free(memory: *mut core::ffi::c_void);
}
fn with_registry<T>(f: impl FnOnce(&mut Registry) -> T) -> T {
    unsafe {
        ql_dx12_policy_lock();
        let result = f(&mut *REGISTRY.0.get());
        ql_dx12_policy_unlock();
        result
    }
}

/// The C caller holds the exact native callback lease while using this copy.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_residency_context(
    device: usize,
    cookie: u64,
    parent: *mut usize,
    runtime: *mut usize,
    callbacks: *mut native_objects::WddmResourceCallbacks,
) -> i32 {
    if parent.is_null() || runtime.is_null() || callbacks.is_null() {
        return INVALID;
    }
    match native_objects::wddm_residency_context(device, cookie) {
        Ok((owner, runtime_handle, copied)) => {
            unsafe {
                parent.write(owner);
                runtime.write(runtime_handle);
                callbacks.write(copied);
            }
            0
        }
        Err(status) => status,
    }
}

// Resolve committed resource aliases before deduplicating allocation leases.
// The following pin revalidates the canonical heap's exact generation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_residency_resource_heap(
    device: usize, cookie: u64, resource: usize, resource_cookie: u64,
    heap: *mut usize, heap_cookie: *mut u64,
) -> i32 {
    if heap.is_null() || heap_cookie.is_null() { return INVALID; }
    let result = match native_resources::residency_heap_for_resource(device, cookie, resource, resource_cookie) {
        Err(INVALID) => native_images::residency_heap_for_resource(device, cookie, resource, resource_cookie),
        result => result,
    };
    match result {
        Ok((storage, generation)) => {
            unsafe { heap.write(storage); heap_cookie.write(generation); }
            0
        }
        Err(status) => status,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_residency_pin(
    device: usize,
    cookie: u64,
    heap: usize,
    heap_cookie: u64,
    operation: u32,
    kind: u32,
    output: *mut u64,
    allocation: *mut u32,
) -> i32 {
    if output.is_null() || allocation.is_null() || operation > 3 {
        return INVALID;
    }
    // Descriptor heaps are CPU shadow arenas. Vulkan descriptor sets are
    // materialized and owned by each submission, not by a pageable heap
    // allocation. Retain the actual shader-visible heap without inventing an
    // OS allocation for its CPU arena or evicting referenced resources.
    let lease = if kind == native_objects::KIND_DESCRIPTOR_HEAP && operation <= 1 {
        match native_descriptors::retain_residency_heap(device, cookie, heap, heap_cookie) {
            Ok((_, lease)) => Lease::Descriptors(lease),
            Err(status) => return status,
        }
    } else if kind == native_objects::KIND_QUERY_HEAP && operation <= 1 {
        // Vulkan query pools and their optional result cache have implicit
        // host residency and no guest allocation handle. Evict is a hint;
        // preserve their contents and existing command/cache ownership.
        match native_queries::retain_query(device, cookie, heap, heap_cookie) {
            Ok(lease) => Lease::Query(lease),
            Err(status) => return status,
        }
    } else if kind == native_objects::KIND_HEAP {
        match native_resources::retain_residency(device, cookie, heap, heap_cookie, operation) {
            Ok(lease) => Lease::Buffer(lease),
            Err(INVALID) => {
                match native_images::retain_residency(device, cookie, heap, heap_cookie, operation)
                {
                    Ok(lease) => Lease::Image(lease),
                    Err(status) => return status,
                }
            }
            Err(status) => return status,
        }
    } else { return INVALID; };
    let handle = lease.allocation();
    // Each temporary pin owns its allocation and exact typed heap lease. Heap
    // allocation and release remain outside the shared native policy lock.
    let pin = unsafe { ql_dx12_native_recording_allocate(core::mem::size_of::<Pin>()) }.cast::<Pin>();
    if pin.is_null() {
        lease.release();
        return NO_MEMORY;
    }
    unsafe { pin.write(Pin { token: 0, next: 0, lease }); }
    let stored = with_registry(|registry| {
        let token = registry.next;
        registry.next = registry.next.checked_add(1).ok_or(NO_MEMORY)?;
        unsafe {
            (*pin).token = token;
            (*pin).next = registry.head;
        }
        registry.head = pin as usize;
        Ok(token)
    });
    let token = match stored {
        Ok(value) => value,
        Err(status) => {
            let held = unsafe { pin.read() };
            unsafe { ql_dx12_native_recording_free(pin.cast()); }
            held.lease.release();
            return status;
        }
    };
    unsafe {
        output.write(token);
        allocation.write(handle);
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_residency_release(token: u64) {
    let address = with_registry(|registry| {
        let mut link = &mut registry.head;
        while *link != 0 {
            let address = *link;
            let pin = unsafe { &mut *(address as *mut Pin) };
            if pin.token == token {
                *link = pin.next;
                return address;
            }
            link = &mut pin.next;
        }
        0
    });
    if address != 0 {
        let pin = address as *mut Pin;
        let held = unsafe { pin.read() };
        unsafe { ql_dx12_native_recording_free(pin.cast()); }
        held.lease.release();
    }
}

/// Commit acknowledged offer/reclaim while the exact owner remains pinned.
#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_native_residency_commit(token: u64, offered: u32) -> i32 {
    if offered > 1 {
        return INVALID;
    }
    with_registry(|registry| {
        let mut address = registry.head;
        let lease = loop {
            if address == 0 { return Err(INVALID); }
            let pin = unsafe { &*(address as *const Pin) };
            if pin.token == token { break &pin.lease; }
            address = pin.next;
        };
        unsafe {
            match lease {
                Lease::Buffer(value) => {
                    native_resources::commit_offered_locked(value, offered != 0)
                }
                Lease::Image(value) => native_images::commit_offered_locked(value, offered != 0),
                Lease::Descriptors(_) | Lease::Query(_) => return Err(INVALID),
            }
        }
        Ok(())
    })
    .map_or_else(|status| status, |()| 0)
}
