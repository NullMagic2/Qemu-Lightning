//! Module: lightning.direct3d12_umd.shader_loader
//! Purpose: Consume the genuine pinned shader dependency from the native UMD.
//! Created: 2026-12-25 (ported from `shader_loader.c` + `shader_native_loader.c`)
//! Architecture: Directly reuses `shader_contract` and `shader_native_contract` Rust
//! ABI layouts. Pins the exact sibling `QemuLightningShader.dll` for process lifetime,
//! validates ABI/commit/integration-patch fingerprints, and copies compiler outputs
//! only into caller-owned storage before releasing every token.
use crate::shader_contract::{
    self as sc, ShaderAbi, ShaderResult, STAGE_COMPUTE, STAGE_PIXEL, STAGE_VERTEX,
};
use crate::shader_native_contract::{
    self as snc, NativeAbi, NativeBindingPlan, NativeBindingRequirements, NativeConstantPlan,
    NativeDeclaredRange, NativeDeclaredSrv, NativeIoRequirements, NativeLogicalBinding,
    NativeMappedPlan, NativeRequest, NativeResourceBinding, NativeSamplerModes, NativeSrvLayouts,
    NativeStreamOutputPlan, NativeStructuredPlan, NativeTablePlan,
};
use crate::shader_native_fingerprint::UPSTREAM_PATCH_SHA256;
use core::ffi::c_void;
use core::mem::size_of;
use core::ptr;

const S_OK: i32 = 0;
const S_FALSE: i32 = 1;
const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;
const E_OUTOFMEMORY: i32 = 0x8007_000Eu32 as i32;
const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;
const E_FAIL: i32 = 0x8000_4005u32 as i32;
const QL_DXGI_ERROR_MORE_DATA: i32 = 0x887A_0003u32 as i32;

pub type ShaderCopyFn = unsafe extern "C" fn(u64, u64, usize, *mut c_void) -> i32;
pub type ShaderReleaseFn = unsafe extern "C" fn(u64) -> i32;

type GetAbiFn = unsafe extern "C" fn(u32, *mut ShaderAbi) -> i32;
type CompileFn = unsafe extern "C" fn(*const c_void, usize, u32, u32, *mut ShaderResult) -> i32;
type GetNativeAbiFn = unsafe extern "C" fn(u32, *mut NativeAbi) -> i32;
type GetNativeFeaturesFn = unsafe extern "C" fn() -> u32;
type GetDeclaredRangesFn =
    unsafe extern "C" fn(*const NativeRequest, u32, *mut NativeDeclaredRange, *mut u32) -> i32;
type GetDeclaredSrvsFn =
    unsafe extern "C" fn(*const NativeRequest, u32, *mut NativeDeclaredSrv, *mut u32) -> i32;
type CompileNativeFn = unsafe extern "C" fn(*const NativeRequest, u32, *mut ShaderResult) -> i32;
type CompileNativeConstantsFn = unsafe extern "C" fn(
    *const NativeRequest,
    u32,
    *const NativeConstantPlan,
    u32,
    *mut ShaderResult,
) -> i32;
type CompileNativeBindingsFn = unsafe extern "C" fn(
    *const NativeRequest,
    u32,
    *const NativeBindingPlan,
    u32,
    *mut ShaderResult,
    u32,
    *mut NativeBindingRequirements,
) -> i32;
type CompileNativeStructuredFn = unsafe extern "C" fn(
    *const NativeRequest,
    u32,
    *const NativeStructuredPlan,
    u32,
    *mut ShaderResult,
    u32,
    *mut NativeBindingRequirements,
) -> i32;
type CompileNativeTablesFn = unsafe extern "C" fn(
    *const NativeRequest,
    u32,
    *const NativeTablePlan,
    u32,
    *mut ShaderResult,
    u32,
    *mut NativeBindingRequirements,
) -> i32;
type CompileNativeIoFn = unsafe extern "C" fn(
    *const NativeRequest,
    u32,
    *const NativeTablePlan,
    u32,
    *mut ShaderResult,
    u32,
    *mut NativeIoRequirements,
) -> i32;
type CompileMappedFn = unsafe extern "C" fn(
    *const NativeRequest,
    u32,
    *const NativeMappedPlan,
    u32,
    *mut ShaderResult,
    u32,
    *mut NativeIoRequirements,
) -> i32;
type CompileSoFn = unsafe extern "C" fn(
    *const NativeRequest,
    u32,
    *const NativeTablePlan,
    u32,
    *const NativeStreamOutputPlan,
    u32,
    *mut ShaderResult,
    u32,
    *mut NativeIoRequirements,
) -> i32;

#[cfg(windows)]
mod os {
    use super::*;

    pub const MAX_PATH: usize = 260;
    pub const GET_MODULE_HANDLE_EX_FLAG_PIN: u32 = 0x0000_0001;
    pub const GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT: u32 = 0x0000_0002;
    pub const GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: u32 = 0x0000_0004;
    pub const LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR: u32 = 0x0000_0100;
    pub const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;

    unsafe extern "system" {
        pub fn GetModuleHandleExW(
            flags: u32,
            name: *const u16,
            out_module: *mut *mut c_void,
        ) -> i32;
        pub fn GetModuleFileNameW(module: *mut c_void, buf: *mut u16, size: u32) -> u32;
        pub fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        pub fn FreeLibrary(module: *mut c_void) -> i32;
        pub fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
        pub fn lstrcmpiW(a: *const u16, b: *const u16) -> i32;
        pub fn GetProcessHeap() -> *mut c_void;
        pub fn HeapAlloc(heap: *mut c_void, flags: u32, bytes: usize) -> *mut c_void;
        pub fn HeapFree(heap: *mut c_void, flags: u32, mem: *mut c_void) -> i32;
    }

    pub unsafe fn proc_addr(module: *mut c_void, name: &'static [u8]) -> *const c_void {
        unsafe { GetProcAddress(module, name.as_ptr()) }
    }

    pub unsafe fn free_module(module: *mut c_void) {
        unsafe {
            FreeLibrary(module);
        }
    }

    pub unsafe fn alloc_scratch(bytes: usize) -> *mut u8 {
        unsafe { HeapAlloc(GetProcessHeap(), 0, bytes).cast() }
    }

    pub unsafe fn free_scratch(ptr: *mut u8, _bytes: usize) {
        if !ptr.is_null() {
            unsafe {
                HeapFree(GetProcessHeap(), 0, ptr.cast());
            }
        }
    }
}

#[cfg(not(windows))]
mod os {
    use super::*;

    pub unsafe fn proc_addr(_module: *mut c_void, _name: &'static [u8]) -> *const c_void {
        ptr::null()
    }

    pub unsafe fn free_module(_module: *mut c_void) {}

    #[cfg(feature = "std")]
    pub unsafe fn alloc_scratch(bytes: usize) -> *mut u8 {
        let Ok(layout) = core::alloc::Layout::from_size_align(bytes.max(1), 8) else {
            return ptr::null_mut();
        };
        unsafe { std::alloc::alloc(layout) }
    }

    #[cfg(feature = "std")]
    pub unsafe fn free_scratch(ptr: *mut u8, bytes: usize) {
        if ptr.is_null() {
            return;
        }
        if let Ok(layout) = core::alloc::Layout::from_size_align(bytes.max(1), 8) {
            unsafe { std::alloc::dealloc(ptr, layout) };
        }
    }

    #[cfg(not(feature = "std"))]
    pub unsafe fn alloc_scratch(_bytes: usize) -> *mut u8 {
        ptr::null_mut()
    }

    #[cfg(not(feature = "std"))]
    pub unsafe fn free_scratch(_ptr: *mut u8, _bytes: usize) {}
}

pub fn valid_shader_abi(abi: &ShaderAbi) -> bool {
    abi.version == sc::VERSION
        && abi.bytes as usize == size_of::<ShaderAbi>()
        && abi.input_limit as usize == sc::MAX_INPUT
        && abi.output_limit as usize == sc::MAX_OUTPUT
        && abi.result_limit as usize == sc::MAX_RESULTS
        && abi.stages == sc::STAGES
        && abi.native_ddi == 0
        && abi.reserved == 0
        && abi.alignment == 0
        && abi.compiler_commit == sc::COMPILER_COMMIT
}

pub fn valid_native_abi(abi: &NativeAbi) -> bool {
    abi.version == snc::NATIVE_VERSION
        && abi.bytes as usize == size_of::<NativeAbi>()
        && abi.stage_mask == snc::NATIVE_STAGE_MASK
        && abi.signature_limit == snc::SIGNATURE_LIMIT
        && abi.token_limit == snc::TOKEN_LIMIT
        && abi.input_limit as usize == sc::MAX_INPUT
        && abi.output_limit as usize == sc::MAX_OUTPUT
        && abi.semantics_version == snc::SEMANTICS_VERSION
        && abi.alignment == 0
        && abi.base_commit == sc::COMPILER_COMMIT
        && abi.integration_patch_sha256 == UPSTREAM_PATCH_SHA256
}

fn zeroed<T>() -> T {
    unsafe { core::mem::zeroed() }
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_shader_load_sibling() -> *mut c_void {
    #[cfg(windows)]
    {
        const NAME: &[u8] = b"QemuLightningShader.dll\0";
        let mut path = [0u16; os::MAX_PATH];
        let mut actual = [0u16; os::MAX_PATH];
        let mut owner = ptr::null_mut();

        let ok = unsafe {
            os::GetModuleHandleExW(
                os::GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | os::GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                (ql_dx12_shader_compile_copy as *const ()).cast::<u16>(),
                &mut owner,
            )
        };
        if ok == 0 {
            return ptr::null_mut();
        }
        let mut length =
            unsafe { os::GetModuleFileNameW(owner, path.as_mut_ptr(), os::MAX_PATH as u32) }
                as usize;
        if length == 0 || length >= os::MAX_PATH {
            return ptr::null_mut();
        }
        while length > 0 && path[length - 1] != b'\\' as u16 {
            length -= 1;
        }
        if length == 0 || length + NAME.len() > os::MAX_PATH {
            return ptr::null_mut();
        }
        for (i, &b) in NAME.iter().enumerate() {
            path[length + i] = u16::from(b);
        }
        let module = unsafe {
            os::LoadLibraryExW(
                path.as_ptr(),
                ptr::null_mut(),
                os::LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | os::LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if module.is_null() {
            return ptr::null_mut();
        }
        let actual_len =
            unsafe { os::GetModuleFileNameW(module, actual.as_mut_ptr(), os::MAX_PATH as u32) }
                as usize;
        if actual_len == 0
            || actual_len >= os::MAX_PATH
            || unsafe { os::lstrcmpiW(actual.as_ptr(), path.as_ptr()) } != 0
        {
            unsafe { os::free_module(module) };
            return ptr::null_mut();
        }
        let mut pinned = ptr::null_mut();
        let pin_ok = unsafe {
            os::GetModuleHandleExW(
                os::GET_MODULE_HANDLE_EX_FLAG_PIN | os::GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                module.cast::<u16>(),
                &mut pinned,
            )
        };
        if pin_ok == 0 || pinned != module {
            unsafe { os::free_module(module) };
            return ptr::null_mut();
        }
        module
    }
    #[cfg(not(windows))]
    {
        ptr::null_mut()
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_shader_copy_owned_result(
    result: *mut ShaderResult,
    stage: u32,
    copy: Option<ShaderCopyFn>,
    release: Option<ShaderReleaseFn>,
    output: *mut c_void,
    capacity: usize,
    required: *mut usize,
) -> i32 {
    let (Some(copy), Some(release)) = (copy, release) else {
        return E_INVALIDARG;
    };
    if result.is_null() || required.is_null() {
        return E_INVALIDARG;
    }
    let res = unsafe { &*result };
    let mut status;
    let mut scratch = ptr::null_mut();
    let code_bytes = res.code_bytes as usize;

    if res.version != sc::VERSION
        || res.bytes as usize != size_of::<ShaderResult>()
        || res.token == 0
        || res.code_bytes == 0
        || res.code_bytes as usize > sc::MAX_OUTPUT
        || res.stage != stage
        || res.reserved != 0
    {
        status = E_FAIL;
    } else if capacity < code_bytes {
        status = QL_DXGI_ERROR_MORE_DATA;
    } else {
        scratch = unsafe { os::alloc_scratch(code_bytes) };
        if scratch.is_null() {
            status = E_OUTOFMEMORY;
        } else {
            status = unsafe { copy(res.token, 0, code_bytes, scratch.cast()) };
        }
    }

    if res.token != 0 && unsafe { release(res.token) } != S_OK {
        status = E_FAIL;
    }

    if status == S_OK {
        unsafe {
            ptr::copy_nonoverlapping(scratch, output.cast::<u8>(), code_bytes);
            required.write(code_bytes);
        }
    } else if status == QL_DXGI_ERROR_MORE_DATA {
        unsafe { required.write(code_bytes) };
    }
    if !scratch.is_null() {
        unsafe { os::free_scratch(scratch, code_bytes) };
    }
    status
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_shader_compile_copy(
    input: *const c_void,
    bytes: usize,
    stage: u32,
    output: *mut c_void,
    capacity: usize,
    required: *mut usize,
) -> i32 {
    let module = ql_dx12_shader_load_sibling();
    if module.is_null() {
        return E_NOINTERFACE;
    }
    let mut status = E_NOINTERFACE;
    let get_abi_p = unsafe { os::proc_addr(module, b"QemuLightningShaderGetAbi\0") };
    let compile_p = unsafe { os::proc_addr(module, b"QemuLightningShaderCompile\0") };
    let copy_p = unsafe { os::proc_addr(module, b"QemuLightningShaderCopy\0") };
    let release_p = unsafe { os::proc_addr(module, b"QemuLightningShaderRelease\0") };

    if !get_abi_p.is_null() && !compile_p.is_null() && !copy_p.is_null() && !release_p.is_null() {
        let get_abi: GetAbiFn = unsafe { core::mem::transmute(get_abi_p) };
        let compile: CompileFn = unsafe { core::mem::transmute(compile_p) };
        let copy: ShaderCopyFn = unsafe { core::mem::transmute(copy_p) };
        let release: ShaderReleaseFn = unsafe { core::mem::transmute(release_p) };
        let mut abi: ShaderAbi = zeroed();
        if unsafe { get_abi(size_of::<ShaderAbi>() as u32, &mut abi) } == S_OK
            && valid_shader_abi(&abi)
        {
            let mut result: ShaderResult = zeroed();
            status = unsafe {
                compile(
                    input,
                    bytes,
                    stage,
                    size_of::<ShaderResult>() as u32,
                    &mut result,
                )
            };
            if status >= 0 {
                status = unsafe {
                    ql_dx12_shader_copy_owned_result(
                        &mut result,
                        stage,
                        Some(copy),
                        Some(release),
                        output,
                        capacity,
                        required,
                    )
                };
            }
        }
    }
    unsafe { os::free_module(module) };
    status
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_shader_native_profile(
    stages: *mut u32,
    features: *mut u32,
) -> i32 {
    if stages.is_null() || features.is_null() {
        return E_INVALIDARG;
    }
    let module = ql_dx12_shader_load_sibling();
    if module.is_null() {
        return E_NOINTERFACE;
    }
    let mut status = E_NOINTERFACE;
    let get_p = unsafe { os::proc_addr(module, b"QemuLightningShaderNativeGetAbi\0") };
    let opt_p = unsafe { os::proc_addr(module, b"QemuLightningShaderNativeGetFeatures\0") };
    let compile_p = unsafe { os::proc_addr(module, b"QemuLightningShaderNativeCompile\0") };
    let copy_p = unsafe { os::proc_addr(module, b"QemuLightningShaderCopy\0") };
    let release_p = unsafe { os::proc_addr(module, b"QemuLightningShaderRelease\0") };
    if !get_p.is_null() && !compile_p.is_null() && !copy_p.is_null() && !release_p.is_null() {
        let get: GetNativeAbiFn = unsafe { core::mem::transmute(get_p) };
        let mut abi: NativeAbi = zeroed();
        if unsafe { get(size_of::<NativeAbi>() as u32, &mut abi) } == S_OK
            && valid_native_abi(&abi)
        {
            let feat = if !opt_p.is_null() {
                let f: GetNativeFeaturesFn = unsafe { core::mem::transmute(opt_p) };
                unsafe { f() & snc::FEATURE_VERTEX_LAYER }
            } else {
                0
            };
            unsafe {
                stages.write(abi.stage_mask);
                features.write(feat);
            }
            status = S_OK;
        }
    }
    unsafe { os::free_module(module) };
    status
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_shader_native_features() -> u32 {
    let (mut stages, mut features) = (0u32, 0u32);
    if unsafe { ql_dx12_shader_native_profile(&mut stages, &mut features) } >= 0 {
        features
    } else {
        0
    }
}

unsafe fn declared_ranges_query(
    request: *const NativeRequest,
    capacity: u32,
    output: *mut NativeDeclaredRange,
    count: *mut u32,
    name: &'static [u8],
) -> i32 {
    let (mut stages, mut features) = (0u32, 0u32);
    let status = unsafe { ql_dx12_shader_native_profile(&mut stages, &mut features) };
    if status < 0 {
        return status;
    }
    let module = ql_dx12_shader_load_sibling();
    if module.is_null() {
        return E_NOINTERFACE;
    }
    let query_p = unsafe { os::proc_addr(module, name) };
    let status = if !query_p.is_null() {
        let query: GetDeclaredRangesFn = unsafe { core::mem::transmute(query_p) };
        unsafe { query(request, capacity, output, count) }
    } else {
        E_NOINTERFACE
    };
    unsafe { os::free_module(module) };
    status
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_shader_native_declared_ranges(
    request: *const NativeRequest,
    capacity: u32,
    output: *mut NativeDeclaredRange,
    count: *mut u32,
) -> i32 {
    unsafe {
        declared_ranges_query(
            request,
            capacity,
            output,
            count,
            b"QemuLightningShaderNativeGetDeclaredRanges\0",
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_shader_native_buffer_srv_ranges(
    request: *const NativeRequest,
    capacity: u32,
    output: *mut NativeDeclaredRange,
    count: *mut u32,
) -> i32 {
    unsafe {
        declared_ranges_query(
            request,
            capacity,
            output,
            count,
            b"QemuLightningShaderNativeGetDeclaredBufferSRVRanges\0",
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_shader_native_srv_types(
    request: *const NativeRequest,
    capacity: u32,
    output: *mut NativeDeclaredSrv,
    count: *mut u32,
) -> i32 {
    let (mut stages, mut features) = (0u32, 0u32);
    let status = unsafe { ql_dx12_shader_native_profile(&mut stages, &mut features) };
    if status < 0 {
        return status;
    }
    let module = ql_dx12_shader_load_sibling();
    if module.is_null() {
        return E_NOINTERFACE;
    }
    let query_p = unsafe { os::proc_addr(module, b"QemuLightningShaderNativeGetDeclaredSRVTypes\0") };
    let status = if !query_p.is_null() {
        let query: GetDeclaredSrvsFn = unsafe { core::mem::transmute(query_p) };
        unsafe { query(request, capacity, output, count) }
    } else {
        E_NOINTERFACE
    };
    unsafe { os::free_module(module) };
    status
}

#[allow(clippy::too_many_arguments)]
unsafe fn compile_native_copy_mapped(
    request: *const NativeRequest,
    constants: *const NativeConstantPlan,
    bindings: *const NativeBindingPlan,
    requirements: *mut NativeBindingRequirements,
    io: *mut NativeIoRequirements,
    strides: *mut u16,
    formats: *mut u16,
    sampled: *mut u64,
    so: *const NativeStreamOutputPlan,
    layouts: *mut NativeSrvLayouts,
    modes: *mut NativeSamplerModes,
    mapped: *const NativeMappedPlan,
    output: *mut c_void,
    capacity: usize,
    required: *mut usize,
) -> i32 {
    if request.is_null()
        || required.is_null()
        || capacity > sc::MAX_OUTPUT
        || (capacity != 0 && output.is_null())
    {
        return E_INVALIDARG;
    }
    let snapshot = unsafe { request.read() };
    let module = ql_dx12_shader_load_sibling();
    if module.is_null() {
        return E_NOINTERFACE;
    }

    let status = unsafe {
        compile_native_with_module(
            module,
            &snapshot,
            constants,
            bindings,
            requirements,
            io,
            strides,
            formats,
            sampled,
            so,
            layouts,
            modes,
            mapped,
            output,
            capacity,
            required,
        )
    };
    unsafe { os::free_module(module) };
    status
}

#[allow(clippy::too_many_arguments)]
unsafe fn compile_native_with_module(
    module: *mut c_void,
    snapshot: &NativeRequest,
    constants: *const NativeConstantPlan,
    bindings: *const NativeBindingPlan,
    requirements: *mut NativeBindingRequirements,
    io: *mut NativeIoRequirements,
    strides: *mut u16,
    formats: *mut u16,
    sampled: *mut u64,
    so: *const NativeStreamOutputPlan,
    layouts: *mut NativeSrvLayouts,
    modes: *mut NativeSamplerModes,
    mapped: *const NativeMappedPlan,
    output: *mut c_void,
    capacity: usize,
    required: *mut usize,
) -> i32 {
    let get_abi_p = unsafe { os::proc_addr(module, b"QemuLightningShaderNativeGetAbi\0") };
    let compile_p = unsafe { os::proc_addr(module, b"QemuLightningShaderNativeCompile\0") };
    let copy_p = unsafe { os::proc_addr(module, b"QemuLightningShaderCopy\0") };
    let release_p = unsafe { os::proc_addr(module, b"QemuLightningShaderRelease\0") };
    if get_abi_p.is_null() || compile_p.is_null() || copy_p.is_null() || release_p.is_null() {
        return E_NOINTERFACE;
    }
    let get_abi: GetNativeAbiFn = unsafe { core::mem::transmute(get_abi_p) };
    let compile: CompileNativeFn = unsafe { core::mem::transmute(compile_p) };
    let copy: ShaderCopyFn = unsafe { core::mem::transmute(copy_p) };
    let release: ShaderReleaseFn = unsafe { core::mem::transmute(release_p) };

    let mut abi: NativeAbi = zeroed();
    if unsafe { get_abi(size_of::<NativeAbi>() as u32, &mut abi) } != S_OK
        || !valid_native_abi(&abi)
    {
        return E_NOINTERFACE;
    }

    let features_p = unsafe { os::proc_addr(module, b"QemuLightningShaderNativeGetFeatures\0") };
    let get_features = || -> Option<u32> {
        if features_p.is_null() {
            None
        } else {
            let f: GetNativeFeaturesFn = unsafe { core::mem::transmute(features_p) };
            Some(unsafe { f() })
        }
    };

    if snapshot.stage == STAGE_VERTEX
        && !snapshot.outputs.is_null()
        && snapshot.output_count <= snc::SIGNATURE_LIMIT
    {
        for idx in 0..snapshot.output_count as usize {
            if unsafe { (*snapshot.outputs.add(idx)).system_value } == snc::SYSTEM_LAYER
                && get_features().is_none_or(|f| f & snc::FEATURE_VERTEX_LAYER == 0)
            {
                return E_NOINTERFACE;
            }
        }
    }
    if snapshot.stage == STAGE_VERTEX
        && !snapshot.inputs.is_null()
        && snapshot.input_count <= snc::SIGNATURE_LIMIT
    {
        for idx in 0..snapshot.input_count as usize {
            if unsafe { (*snapshot.inputs.add(idx)).system_value } == snc::SYSTEM_NONE
                && get_features().is_none_or(|f| f & snc::FEATURE_VERTEX_INPUT == 0)
            {
                return E_NOINTERFACE;
            }
        }
    }
    let feat = get_features();
    if !bindings.is_null() {
        let b = unsafe { &*bindings };
        let n = (b.count as usize).min(64);
        for item in &b.bindings[..n] {
            if item.kind == snc::BINDING_ROOT_UNIFORM
                && feat.is_none_or(|f| f & snc::FEATURE_ROOT_UNIFORMS == 0)
            {
                return E_NOINTERFACE;
            }
            if item.kind == snc::BINDING_DESCRIPTOR_SRV
                && feat.is_none_or(|f| f & snc::FEATURE_STORAGE_SRVS == 0)
            {
                return E_NOINTERFACE;
            }
        }
    }

    let mut result: ShaderResult = zeroed();
    let mut resource_requirements = NativeBindingRequirements::default();
    let mut io_usage = NativeIoRequirements::default();

    let mut status: i32;
    if !mapped.is_null() {
        let p = unsafe { os::proc_addr(module, b"QemuLightningShaderNativeCompileMappedResources\0") };
        if p.is_null() || bindings.is_null() || io.is_null() || sampled.is_null() {
            return E_NOINTERFACE;
        }
        let f: CompileMappedFn = unsafe { core::mem::transmute(p) };
        status = unsafe {
            f(
                snapshot,
                size_of::<NativeMappedPlan>() as u32,
                mapped,
                size_of::<ShaderResult>() as u32,
                &mut result,
                size_of::<NativeIoRequirements>() as u32,
                &mut io_usage,
            )
        };
        resource_requirements.resource_bytes = io_usage.resource_bytes;
    } else if !so.is_null() {
        let p = unsafe {
            os::proc_addr(
                module,
                b"QemuLightningShaderNativeCompileGeometryStreamOutput\0",
            )
        };
        if bindings.is_null()
            || io.is_null()
            || sampled.is_null()
            || p.is_null()
            || feat.is_none_or(|f| f & snc::FEATURE_STREAM_OUTPUT == 0)
        {
            return E_NOINTERFACE;
        }
        let f: CompileSoFn = unsafe { core::mem::transmute(p) };
        let frame = NativeTablePlan {
            version: snc::TABLE_VERSION,
            bytes: size_of::<NativeTablePlan>() as u32,
            flags: 6,
            reserved: 0,
            bindings: unsafe { bindings.read() },
        };
        status = unsafe {
            f(
                snapshot,
                size_of::<NativeTablePlan>() as u32,
                &frame,
                size_of::<NativeStreamOutputPlan>() as u32,
                so,
                size_of::<ShaderResult>() as u32,
                &mut result,
                size_of::<NativeIoRequirements>() as u32,
                &mut io_usage,
            )
        };
    } else if !sampled.is_null() && snapshot.stage == STAGE_COMPUTE {
        let p = unsafe { os::proc_addr(module, b"QemuLightningShaderNativeCompileComputeResources\0") };
        let Some(f_bits) = feat else {
            return E_NOINTERFACE;
        };
        if bindings.is_null() || p.is_null() || (f_bits & snc::FEATURE_DRIVER_COMPUTE) == 0 {
            return E_NOINTERFACE;
        }
        let f: CompileNativeTablesFn = unsafe { core::mem::transmute(p) };
        let flags = if (f_bits & snc::FEATURE_COMPUTE_IMAGES) != 0 {
            6
        } else if (f_bits & snc::FEATURE_TYPED_BUFFERS) != 0 {
            5
        } else {
            4
        };
        let frame = NativeTablePlan {
            version: snc::TABLE_VERSION,
            bytes: size_of::<NativeTablePlan>() as u32,
            flags,
            reserved: 0,
            bindings: unsafe { bindings.read() },
        };
        status = unsafe {
            f(
                snapshot,
                size_of::<NativeTablePlan>() as u32,
                &frame,
                size_of::<ShaderResult>() as u32,
                &mut result,
                size_of::<NativeBindingRequirements>() as u32,
                &mut resource_requirements,
            )
        };
        io_usage.resource_bytes = resource_requirements.resource_bytes;
    } else if !sampled.is_null() {
        let Some(f_bits) = feat else {
            return E_NOINTERFACE;
        };
        let driver_resources = (f_bits & snc::FEATURE_DRIVER_RESOURCES) != 0;
        let sym: &'static [u8] = if driver_resources {
            b"QemuLightningShaderNativeCompileDriverResources\0"
        } else {
            b"QemuLightningShaderNativeCompileSampledTextures\0"
        };
        let p = unsafe { os::proc_addr(module, sym) };
        if bindings.is_null()
            || io.is_null()
            || p.is_null()
            || (f_bits & snc::FEATURE_SAMPLED_TEXTURES) == 0
        {
            return E_NOINTERFACE;
        }
        let f: CompileNativeIoFn = unsafe { core::mem::transmute(p) };
        let b = unsafe { bindings.read() };
        let mut frame = NativeTablePlan {
            version: snc::TABLE_VERSION,
            bytes: size_of::<NativeTablePlan>() as u32,
            flags: if driver_resources { 3 } else { 1 },
            reserved: 0,
            bindings: b,
        };
        let mut advanced = false;
        let mut general_plan = true;
        for item in &b.bindings[..(b.count as usize).min(64)] {
            if matches!(
                item.kind,
                snc::BINDING_DESCRIPTOR_UAV
                    | snc::BINDING_IMAGE_ARRAY
                    | snc::BINDING_SAMPLER_ARRAY
                    | snc::BINDING_CBV_ARRAY
                    | snc::BINDING_UAV_ARRAY
            ) {
                advanced = true;
            }
            if matches!(item.kind, snc::BINDING_CBV | snc::BINDING_SRV | snc::BINDING_UAV) {
                general_plan = false;
            }
        }
        status = if advanced {
            E_NOINTERFACE
        } else {
            unsafe {
                f(
                    snapshot,
                    size_of::<NativeTablePlan>() as u32,
                    &frame,
                    size_of::<ShaderResult>() as u32,
                    &mut result,
                    size_of::<NativeIoRequirements>() as u32,
                    &mut io_usage,
                )
            }
        };
        if status == E_NOINTERFACE
            && general_plan
            && (f_bits & snc::FEATURE_GRAPHICS_RESOURCES) != 0
        {
            let gp =
                unsafe { os::proc_addr(module, b"QemuLightningShaderNativeCompileGraphicsResources\0") };
            frame.flags = 6;
            status = if !gp.is_null() {
                let gf: CompileNativeIoFn = unsafe { core::mem::transmute(gp) };
                unsafe {
                    gf(
                        snapshot,
                        size_of::<NativeTablePlan>() as u32,
                        &frame,
                        size_of::<ShaderResult>() as u32,
                        &mut result,
                        size_of::<NativeIoRequirements>() as u32,
                        &mut io_usage,
                    )
                }
            } else {
                E_NOINTERFACE
            };
        }
    } else if !io.is_null() {
        let Some(f_bits) = feat else {
            return S_FALSE;
        };
        if (f_bits & snc::FEATURE_STAGE_IO) == 0 {
            return S_FALSE;
        }
        let driver_resources = (f_bits & snc::FEATURE_DRIVER_RESOURCES) != 0;
        let sym: &'static [u8] = if driver_resources {
            b"QemuLightningShaderNativeCompileDriverResources\0"
        } else if snapshot.stage == STAGE_VERTEX && (f_bits & snc::FEATURE_VERTEX_CONTROL_FLOW) != 0
        {
            b"QemuLightningShaderNativeCompileVertexControlFlow\0"
        } else if snapshot.stage == STAGE_VERTEX && (f_bits & snc::FEATURE_VERTEX_OPERATIONS) != 0 {
            b"QemuLightningShaderNativeCompileVertexOperations\0"
        } else if snapshot.stage == STAGE_VERTEX && (f_bits & snc::FEATURE_VERTEX_POINT_SIZE) != 0 {
            b"QemuLightningShaderNativeCompileVertexPointSize\0"
        } else if snapshot.stage == STAGE_PIXEL && (f_bits & snc::FEATURE_PIXEL_COVERAGE_GUARD) != 0
        {
            b"QemuLightningShaderNativeCompilePixelCoverage\0"
        } else if snapshot.stage == STAGE_PIXEL && (f_bits & snc::FEATURE_PIXEL_CONTROL_FLOW) != 0 {
            b"QemuLightningShaderNativeCompilePixelControlFlow\0"
        } else if snapshot.stage == STAGE_PIXEL && (f_bits & snc::FEATURE_PIXEL_MULTI_OUTPUT) != 0 {
            b"QemuLightningShaderNativeCompilePixelMultiOutput\0"
        } else if snapshot.stage == STAGE_PIXEL && (f_bits & snc::FEATURE_PIXEL_DERIVATIVES) != 0 {
            b"QemuLightningShaderNativeCompilePixelDerivatives\0"
        } else if snapshot.stage == STAGE_PIXEL
            && (f_bits & snc::FEATURE_PIXEL_SOURCE_MODIFIERS) != 0
        {
            b"QemuLightningShaderNativeCompilePixelSourceModifiers\0"
        } else if snapshot.stage == STAGE_PIXEL && (f_bits & snc::FEATURE_PIXEL_DOT_PRODUCTS) != 0 {
            b"QemuLightningShaderNativeCompilePixelDotProducts\0"
        } else {
            b"QemuLightningShaderNativeCompileStageIo\0"
        };
        let p = unsafe { os::proc_addr(module, sym) };
        if p.is_null() || bindings.is_null() {
            return E_NOINTERFACE;
        }
        let f: CompileNativeIoFn = unsafe { core::mem::transmute(p) };
        let frame = NativeTablePlan {
            version: snc::TABLE_VERSION,
            bytes: size_of::<NativeTablePlan>() as u32,
            flags: if driver_resources { 2 } else { 0 },
            reserved: 0,
            bindings: unsafe { bindings.read() },
        };
        status = unsafe {
            f(
                snapshot,
                size_of::<NativeTablePlan>() as u32,
                &frame,
                size_of::<ShaderResult>() as u32,
                &mut result,
                size_of::<NativeIoRequirements>() as u32,
                &mut io_usage,
            )
        };
        if status == E_NOINTERFACE
            && snapshot.stage == STAGE_VERTEX
            && (f_bits & (snc::FEATURE_VERTEX_OPERATIONS | snc::FEATURE_VERTEX_CONTROL_FLOW)) == 0
            && (f_bits & snc::FEATURE_VERTEX_POINT_SIZE) != 0
        {
            let op = unsafe { os::proc_addr(module, b"QemuLightningShaderNativeCompileStageIo\0") };
            if !op.is_null() {
                let of: CompileNativeIoFn = unsafe { core::mem::transmute(op) };
                status = unsafe {
                    of(
                        snapshot,
                        size_of::<NativeTablePlan>() as u32,
                        &frame,
                        size_of::<ShaderResult>() as u32,
                        &mut result,
                        size_of::<NativeIoRequirements>() as u32,
                        &mut io_usage,
                    )
                };
            }
        }
    } else if snapshot.stage == STAGE_PIXEL
        && feat.is_some_and(|f| {
            (f & (snc::FEATURE_PIXEL_ARITHMETIC
                | snc::FEATURE_PIXEL_MATH
                | snc::FEATURE_PIXEL_SATURATION))
                != 0
        })
    {
        let f_bits = feat.unwrap();
        let sym: &'static [u8] = if (f_bits & snc::FEATURE_PIXEL_SATURATION) != 0 {
            b"QemuLightningShaderNativeCompilePixelSaturation\0"
        } else if (f_bits & snc::FEATURE_PIXEL_MATH) != 0 {
            b"QemuLightningShaderNativeCompilePixelMath\0"
        } else {
            b"QemuLightningShaderNativeCompilePixelArithmetic\0"
        };
        let p = unsafe { os::proc_addr(module, sym) };
        if p.is_null() {
            return E_NOINTERFACE;
        }
        let f: CompileNativeTablesFn = unsafe { core::mem::transmute(p) };
        let mut frame = NativeTablePlan {
            version: snc::TABLE_VERSION,
            bytes: size_of::<NativeTablePlan>() as u32,
            flags: 0,
            reserved: 0,
            bindings: NativeBindingPlan {
                count: 0,
                words: 0,
                descriptors: 0,
                reserved: 0,
                bindings: [NativeResourceBinding::default(); 64],
            },
        };
        if !bindings.is_null() {
            frame.bindings = unsafe { bindings.read() };
        } else if !constants.is_null() {
            let c = unsafe { &*constants };
            if c.count > 64 {
                return E_INVALIDARG;
            }
            frame.bindings.count = c.count;
            frame.bindings.words = c.words;
            for i in 0..c.count as usize {
                let src = c.bindings[i];
                frame.bindings.bindings[i] = NativeResourceBinding {
                    kind: snc::BINDING_CONSTANTS,
                    register: src.register,
                    space: src.space,
                    words: src.words,
                    visibility: src.visibility,
                    offset: src.offset,
                };
            }
        }
        status = unsafe {
            f(
                snapshot,
                size_of::<NativeTablePlan>() as u32,
                &frame,
                size_of::<ShaderResult>() as u32,
                &mut result,
                size_of::<NativeBindingRequirements>() as u32,
                &mut resource_requirements,
            )
        };
    } else if !bindings.is_null() {
        let Some(f_bits) = feat else {
            return E_NOINTERFACE;
        };
        let b = unsafe { &*bindings };
        let n = (b.count as usize).min(64);
        let srv = b.bindings[..n].iter().any(|x| x.kind == snc::BINDING_SRV);
        let uav = b.bindings[..n].iter().any(|x| x.kind == snc::BINDING_UAV);
        let sym: &'static [u8] = if uav {
            b"QemuLightningShaderNativeCompileStorageBindings\0"
        } else if srv {
            b"QemuLightningShaderNativeCompileRootBuffers\0"
        } else {
            b"QemuLightningShaderNativeCompileBindings\0"
        };
        let p = unsafe { os::proc_addr(module, sym) };
        let needed = if uav {
            snc::FEATURE_ROOT_UAV
        } else if srv {
            snc::FEATURE_ROOT_SRV
        } else {
            snc::FEATURE_ROOT_CBV
        };
        if (f_bits & needed) == 0 || p.is_null() {
            return E_NOINTERFACE;
        }
        let tables = b.bindings[..n]
            .iter()
            .any(|x| x.kind == snc::BINDING_TABLE_CBV);
        if tables {
            let tp =
                unsafe { os::proc_addr(module, b"QemuLightningShaderNativeCompileDescriptorTables\0") };
            if (f_bits & snc::FEATURE_DESCRIPTOR_TABLES) == 0 || tp.is_null() {
                return E_NOINTERFACE;
            }
            let tf: CompileNativeTablesFn = unsafe { core::mem::transmute(tp) };
            let frame = NativeTablePlan {
                version: snc::TABLE_VERSION,
                bytes: size_of::<NativeTablePlan>() as u32,
                flags: 0,
                reserved: 0,
                bindings: *b,
            };
            status = unsafe {
                tf(
                    snapshot,
                    size_of::<NativeTablePlan>() as u32,
                    &frame,
                    size_of::<ShaderResult>() as u32,
                    &mut result,
                    size_of::<NativeBindingRequirements>() as u32,
                    &mut resource_requirements,
                )
            };
        } else if (f_bits & snc::FEATURE_STRUCTURED_BUFFERS) != 0 {
            let sp = unsafe {
                os::proc_addr(module, b"QemuLightningShaderNativeCompileStructuredBindings\0")
            };
            if sp.is_null() {
                return E_NOINTERFACE;
            }
            let sf: CompileNativeStructuredFn = unsafe { core::mem::transmute(sp) };
            let frame = NativeStructuredPlan {
                version: snc::STRUCTURED_VERSION,
                bytes: size_of::<NativeStructuredPlan>() as u32,
                flags: 0,
                reserved: 0,
                bindings: *b,
            };
            status = unsafe {
                sf(
                    snapshot,
                    size_of::<NativeStructuredPlan>() as u32,
                    &frame,
                    size_of::<ShaderResult>() as u32,
                    &mut result,
                    size_of::<NativeBindingRequirements>() as u32,
                    &mut resource_requirements,
                )
            };
        } else {
            let rf: CompileNativeBindingsFn = unsafe { core::mem::transmute(p) };
            status = unsafe {
                rf(
                    snapshot,
                    size_of::<NativeBindingPlan>() as u32,
                    bindings,
                    size_of::<ShaderResult>() as u32,
                    &mut result,
                    size_of::<NativeBindingRequirements>() as u32,
                    &mut resource_requirements,
                )
            };
        }
    } else if !constants.is_null() {
        let Some(f_bits) = feat else {
            return E_NOINTERFACE;
        };
        let cp = unsafe { os::proc_addr(module, b"QemuLightningShaderNativeCompileConstants\0") };
        if (f_bits & snc::FEATURE_ROOT_CONSTANTS) == 0 || cp.is_null() {
            return E_NOINTERFACE;
        }
        let cf: CompileNativeConstantsFn = unsafe { core::mem::transmute(cp) };
        status = unsafe {
            cf(
                snapshot,
                size_of::<NativeConstantPlan>() as u32,
                constants,
                size_of::<ShaderResult>() as u32,
                &mut result,
            )
        };
    } else {
        status = unsafe { compile(snapshot, size_of::<ShaderResult>() as u32, &mut result) };
    }

    if status < 0 {
        return status;
    }

    let mut layout_usage = NativeSrvLayouts::EMPTY;
    let mut has_layouts = false;
    if !layouts.is_null() {
        let mut gp =
            unsafe { os::proc_addr(module, b"QemuLightningShaderNativeGetResourceLayouts\0") };
        if gp.is_null() {
            gp = unsafe { os::proc_addr(module, b"QemuLightningShaderNativeGetSrvLayouts\0") };
        }
        if !gp.is_null() {
            type GetLayoutsFn = unsafe extern "C" fn(u64, u32, *mut NativeSrvLayouts) -> i32;
            let get: GetLayoutsFn = unsafe { core::mem::transmute(gp) };
            status =
                unsafe { get(result.token, size_of::<NativeSrvLayouts>() as u32, &mut layout_usage) };
            if status < 0
                || !matches!(
                    layout_usage.version,
                    snc::SRV_LAYOUT_VERSION | snc::RESOURCE_LAYOUT_VERSION
                )
                || layout_usage.bytes as usize != size_of::<NativeSrvLayouts>()
                || layout_usage.count as usize > snc::SRV_LAYOUT_LIMIT
                || layout_usage.reserved != 0
            {
                if status >= 0 {
                    status = E_NOINTERFACE;
                }
                unsafe { release(result.token) };
                return status;
            }
            has_layouts = true;
        }
    }

    let mut sampler_usage: NativeSamplerModes = zeroed();
    if !modes.is_null() {
        let gp = unsafe { os::proc_addr(module, b"QemuLightningShaderNativeGetSamplerModes\0") };
        if !gp.is_null() {
            type GetModesFn = unsafe extern "C" fn(u64, u32, *mut NativeSamplerModes) -> i32;
            let get: GetModesFn = unsafe { core::mem::transmute(gp) };
            status = unsafe {
                get(
                    result.token,
                    size_of::<NativeSamplerModes>() as u32,
                    &mut sampler_usage,
                )
            };
            if status < 0
                || sampler_usage.version != 1
                || sampler_usage.bytes as usize != size_of::<NativeSamplerModes>()
                || sampler_usage.reserved != [0, 0]
            {
                if status >= 0 {
                    status = E_NOINTERFACE;
                }
                unsafe { release(result.token) };
                return status;
            }
        }
    }

    if !strides.is_null() && has_layouts {
        unsafe { ptr::copy_nonoverlapping(layout_usage.strides.as_ptr(), strides, 64) };
    } else if !strides.is_null() {
        let gp = unsafe { os::proc_addr(module, b"QemuLightningShaderNativeGetBufferStrides\0") };
        if !gp.is_null() {
            type GetStridesFn = unsafe extern "C" fn(u64, u32, *mut u16) -> i32;
            let get: GetStridesFn = unsafe { core::mem::transmute(gp) };
            status = unsafe { get(result.token, (64 * size_of::<u16>()) as u32, strides) };
            if status < 0 {
                unsafe { release(result.token) };
                return status;
            }
        } else {
            unsafe { ptr::write_bytes(strides, 0, 64) };
        }
    }

    let mut format_usage = [0u16; 64];
    if !formats.is_null() && has_layouts {
        format_usage = layout_usage.formats;
    } else if !formats.is_null()
        && feat.is_some_and(|f| (f & snc::FEATURE_TYPED_BUFFERS) != 0)
    {
        let gp = unsafe { os::proc_addr(module, b"QemuLightningShaderNativeGetBufferFormats\0") };
        status = if !gp.is_null() {
            type GetFormatsFn = unsafe extern "C" fn(u64, u32, *mut u16) -> i32;
            let get: GetFormatsFn = unsafe { core::mem::transmute(gp) };
            unsafe { get(result.token, size_of::<[u16; 64]>() as u32, format_usage.as_mut_ptr()) }
        } else {
            E_NOINTERFACE
        };
        if status < 0 {
            unsafe { release(result.token) };
            return status;
        }
    }

    let get_images_p =
        unsafe { os::proc_addr(module, b"QemuLightningShaderNativeGetStorageImageBindings\0") };
    if !get_images_p.is_null() {
        type GetU64Fn = unsafe extern "C" fn(u64, u32, *mut u64) -> i32;
        let get: GetU64Fn = unsafe { core::mem::transmute(get_images_p) };
        let mut images = 0u64;
        status = unsafe { get(result.token, 8, &mut images) };
        if status < 0 || (images != 0 && sampled.is_null()) {
            if status >= 0 {
                status = E_NOINTERFACE;
            }
            unsafe { release(result.token) };
            return status;
        }
    }

    let mut sampled_usage = [0u64; 6];
    if !sampled.is_null() {
        type GetU64Fn = unsafe extern "C" fn(u64, u32, *mut u64) -> i32;
        let roots = feat.is_some_and(|f| (f & snc::FEATURE_ROOT_UNIFORMS) != 0);
        let sym: &'static [u8] = if roots {
            b"QemuLightningShaderNativeGetDescriptorBindings\0"
        } else {
            b"QemuLightningShaderNativeGetSampledBindings\0"
        };
        let gp = unsafe { os::proc_addr(module, sym) };
        status = if !gp.is_null() {
            let get: GetU64Fn = unsafe { core::mem::transmute(gp) };
            unsafe { get(result.token, if roots { 24 } else { 16 }, sampled_usage.as_mut_ptr()) }
        } else {
            E_NOINTERFACE
        };
        if status < 0 {
            unsafe { release(result.token) };
            return status;
        }
        if feat.is_some_and(|f| (f & snc::FEATURE_STORAGE_SRVS) != 0) {
            let sp =
                unsafe { os::proc_addr(module, b"QemuLightningShaderNativeGetStorageBindings\0") };
            status = if !sp.is_null() {
                let get: GetU64Fn = unsafe { core::mem::transmute(sp) };
                unsafe { get(result.token, 8, &mut sampled_usage[3]) }
            } else {
                E_NOINTERFACE
            };
            if status < 0 {
                unsafe { release(result.token) };
                return status;
            }
        }
    }
    if !sampled.is_null()
        && (snapshot.stage == STAGE_COMPUTE
            || feat.is_some_and(|f| (f & snc::FEATURE_GRAPHICS_RESOURCES) != 0))
    {
        type GetU64Fn = unsafe extern "C" fn(u64, u32, *mut u64) -> i32;
        let cp = unsafe { os::proc_addr(module, b"QemuLightningShaderNativeGetComputeBindings\0") };
        status = if !cp.is_null() {
            let get: GetU64Fn = unsafe { core::mem::transmute(cp) };
            unsafe { get(result.token, 16, &mut sampled_usage[4]) }
        } else {
            E_NOINTERFACE
        };
        if status < 0 {
            unsafe { release(result.token) };
            return status;
        }
    }

    status = unsafe {
        ql_dx12_shader_copy_owned_result(
            &mut result,
            snapshot.stage,
            Some(copy),
            Some(release),
            output,
            capacity,
            required,
        )
    };
    if status == S_OK || status == QL_DXGI_ERROR_MORE_DATA {
        if !formats.is_null() {
            unsafe { ptr::copy_nonoverlapping(format_usage.as_ptr(), formats, 64) };
        }
        if !sampled.is_null() {
            unsafe { ptr::copy_nonoverlapping(sampled_usage.as_ptr(), sampled, 6) };
        }
        if !requirements.is_null() {
            unsafe { requirements.write(resource_requirements) };
        }
        if !io.is_null() {
            unsafe { io.write(io_usage) };
        }
        if !layouts.is_null() {
            unsafe { layouts.write(layout_usage) };
        }
        if !modes.is_null() {
            unsafe { modes.write(sampler_usage) };
        }
    }
    status
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_shader_native_compile_copy(
    request: *const NativeRequest,
    output: *mut c_void,
    capacity: usize,
    required: *mut usize,
) -> i32 {
    unsafe {
        compile_native_copy_mapped(
            request,
            ptr::null(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
            output,
            capacity,
            required,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_shader_native_compile_constants_copy(
    request: *const NativeRequest,
    constants: *const NativeConstantPlan,
    output: *mut c_void,
    capacity: usize,
    required: *mut usize,
) -> i32 {
    if constants.is_null() {
        return E_INVALIDARG;
    }
    unsafe {
        compile_native_copy_mapped(
            request,
            constants,
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
            output,
            capacity,
            required,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_shader_native_compile_bindings_copy(
    request: *const NativeRequest,
    bindings: *const NativeBindingPlan,
    requirements: *mut NativeBindingRequirements,
    strides: *mut u16,
    output: *mut c_void,
    capacity: usize,
    required: *mut usize,
) -> i32 {
    if bindings.is_null() || requirements.is_null() {
        return E_INVALIDARG;
    }
    unsafe {
        compile_native_copy_mapped(
            request,
            ptr::null(),
            bindings,
            requirements,
            ptr::null_mut(),
            strides,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
            output,
            capacity,
            required,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_shader_native_try_stage_io_copy(
    request: *const NativeRequest,
    bindings: *const NativeBindingPlan,
    io: *mut NativeIoRequirements,
    strides: *mut u16,
    output: *mut c_void,
    capacity: usize,
    required: *mut usize,
) -> i32 {
    if bindings.is_null() || io.is_null() {
        return E_INVALIDARG;
    }
    unsafe {
        compile_native_copy_mapped(
            request,
            ptr::null(),
            bindings,
            ptr::null_mut(),
            io,
            strides,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
            output,
            capacity,
            required,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_shader_native_sampled_copy(
    request: *const NativeRequest,
    bindings: *const NativeBindingPlan,
    io: *mut NativeIoRequirements,
    strides: *mut u16,
    formats: *mut u16,
    sampled: *mut u64,
    layouts: *mut NativeSrvLayouts,
    output: *mut c_void,
    capacity: usize,
    required: *mut usize,
) -> i32 {
    if bindings.is_null() || io.is_null() || sampled.is_null() {
        return E_INVALIDARG;
    }
    unsafe {
        compile_native_copy_mapped(
            request,
            ptr::null(),
            bindings,
            ptr::null_mut(),
            io,
            strides,
            formats,
            sampled,
            ptr::null(),
            layouts,
            ptr::null_mut(),
            ptr::null(),
            output,
            capacity,
            required,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_shader_native_stream_output_copy(
    request: *const NativeRequest,
    bindings: *const NativeBindingPlan,
    so: *const NativeStreamOutputPlan,
    io: *mut NativeIoRequirements,
    strides: *mut u16,
    formats: *mut u16,
    sampled: *mut u64,
    layouts: *mut NativeSrvLayouts,
    output: *mut c_void,
    capacity: usize,
    required: *mut usize,
) -> i32 {
    unsafe {
        compile_native_copy_mapped(
            request,
            ptr::null(),
            bindings,
            ptr::null_mut(),
            io,
            strides,
            formats,
            sampled,
            so,
            layouts,
            ptr::null_mut(),
            ptr::null(),
            output,
            capacity,
            required,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_shader_native_sampled_usage_copy(
    request: *const NativeRequest,
    bindings: *const NativeBindingPlan,
    io: *mut NativeIoRequirements,
    strides: *mut u16,
    formats: *mut u16,
    sampled: *mut u64,
    layouts: *mut NativeSrvLayouts,
    modes: *mut NativeSamplerModes,
    output: *mut c_void,
    capacity: usize,
    required: *mut usize,
) -> i32 {
    if bindings.is_null() || io.is_null() || sampled.is_null() || modes.is_null() {
        return E_INVALIDARG;
    }
    unsafe {
        compile_native_copy_mapped(
            request,
            ptr::null(),
            bindings,
            ptr::null_mut(),
            io,
            strides,
            formats,
            sampled,
            ptr::null(),
            layouts,
            modes,
            ptr::null(),
            output,
            capacity,
            required,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_shader_native_stream_output_usage_copy(
    request: *const NativeRequest,
    bindings: *const NativeBindingPlan,
    so: *const NativeStreamOutputPlan,
    io: *mut NativeIoRequirements,
    strides: *mut u16,
    formats: *mut u16,
    sampled: *mut u64,
    layouts: *mut NativeSrvLayouts,
    modes: *mut NativeSamplerModes,
    output: *mut c_void,
    capacity: usize,
    required: *mut usize,
) -> i32 {
    unsafe {
        compile_native_copy_mapped(
            request,
            ptr::null(),
            bindings,
            ptr::null_mut(),
            io,
            strides,
            formats,
            sampled,
            so,
            layouts,
            modes,
            ptr::null(),
            output,
            capacity,
            required,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_shader_native_mapped_usage_copy(
    request: *const NativeRequest,
    bindings: *const NativeBindingPlan,
    logical: *const NativeLogicalBinding,
    logical_count: u32,
    so: *const NativeStreamOutputPlan,
    io: *mut NativeIoRequirements,
    strides: *mut u16,
    formats: *mut u16,
    sampled: *mut u64,
    layouts: *mut NativeSrvLayouts,
    modes: *mut NativeSamplerModes,
    output: *mut c_void,
    capacity: usize,
    required: *mut usize,
) -> i32 {
    if bindings.is_null()
        || logical.is_null()
        || logical_count == 0
        || io.is_null()
        || sampled.is_null()
        || modes.is_null()
    {
        return E_INVALIDARG;
    }
    let mapped = NativeMappedPlan {
        version: snc::MAPPED_VERSION,
        bytes: size_of::<NativeMappedPlan>() as u32,
        logical_count,
        reserved: 0,
        physical: NativeTablePlan {
            version: snc::TABLE_VERSION,
            bytes: size_of::<NativeTablePlan>() as u32,
            flags: 6,
            reserved: 0,
            bindings: unsafe { bindings.read() },
        },
        logical,
        stream_output: so,
    };
    unsafe {
        compile_native_copy_mapped(
            request,
            ptr::null(),
            bindings,
            ptr::null_mut(),
            io,
            strides,
            formats,
            sampled,
            so,
            layouts,
            modes,
            &mapped,
            output,
            capacity,
            required,
        )
    }
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;
    use core::sync::atomic::{AtomicU64, Ordering};

    static RELEASED_TOKEN: AtomicU64 = AtomicU64::new(0);

    unsafe extern "C" fn mock_copy(token: u64, offset: u64, bytes: usize, dst: *mut c_void) -> i32 {
        assert_eq!(token, 77);
        assert_eq!(offset, 0);
        for i in 0..bytes {
            unsafe { dst.cast::<u8>().add(i).write((i as u8).wrapping_mul(3) ^ 0x5A) };
        }
        S_OK
    }

    unsafe extern "C" fn mock_release(token: u64) -> i32 {
        RELEASED_TOKEN.store(token, Ordering::SeqCst);
        S_OK
    }

    #[test]
    fn copy_owned_result_copies_bytes_and_always_releases_token() {
        let mut res = ShaderResult {
            version: sc::VERSION,
            bytes: size_of::<ShaderResult>() as u32,
            token: 77,
            code_bytes: 16,
            stage: STAGE_VERTEX,
            reserved: 0,
        };
        let mut out = [0u8; 16];
        let mut req = 0usize;

        // Insufficient capacity returns MORE_DATA, writes required bytes, and still releases token.
        RELEASED_TOKEN.store(0, Ordering::SeqCst);
        let status = unsafe {
            ql_dx12_shader_copy_owned_result(
                &mut res,
                STAGE_VERTEX,
                Some(mock_copy),
                Some(mock_release),
                out.as_mut_ptr().cast(),
                8,
                &mut req,
            )
        };
        assert_eq!(status, QL_DXGI_ERROR_MORE_DATA);
        assert_eq!(req, 16);
        assert_eq!(RELEASED_TOKEN.load(Ordering::SeqCst), 77);

        // Exact capacity succeeds and copies payload.
        RELEASED_TOKEN.store(0, Ordering::SeqCst);
        let status = unsafe {
            ql_dx12_shader_copy_owned_result(
                &mut res,
                STAGE_VERTEX,
                Some(mock_copy),
                Some(mock_release),
                out.as_mut_ptr().cast(),
                16,
                &mut req,
            )
        };
        assert_eq!(status, S_OK);
        assert_eq!(req, 16);
        assert_eq!(RELEASED_TOKEN.load(Ordering::SeqCst), 77);
        assert_eq!(out[0], 0x5A);
        assert_eq!(out[5], 15 ^ 0x5A);

        // Stage mismatch fails cleanly and still releases token.
        RELEASED_TOKEN.store(0, Ordering::SeqCst);
        let status = unsafe {
            ql_dx12_shader_copy_owned_result(
                &mut res,
                STAGE_PIXEL,
                Some(mock_copy),
                Some(mock_release),
                out.as_mut_ptr().cast(),
                16,
                &mut req,
            )
        };
        assert_eq!(status, E_FAIL);
        assert_eq!(RELEASED_TOKEN.load(Ordering::SeqCst), 77);
    }

    #[test]
    fn abi_validators_check_commit_and_patch_fingerprints() {
        let mut abi = ShaderAbi {
            version: sc::VERSION,
            bytes: size_of::<ShaderAbi>() as u32,
            input_limit: sc::MAX_INPUT as u32,
            output_limit: sc::MAX_OUTPUT as u32,
            result_limit: sc::MAX_RESULTS as u32,
            stages: sc::STAGES,
            native_ddi: 0,
            reserved: 0,
            compiler_commit: sc::COMPILER_COMMIT,
            alignment: 0,
        };
        assert!(valid_shader_abi(&abi));
        abi.compiler_commit[0] ^= 1;
        assert!(!valid_shader_abi(&abi));

        let mut nabi = NativeAbi {
            version: snc::NATIVE_VERSION,
            bytes: size_of::<NativeAbi>() as u32,
            stage_mask: snc::NATIVE_STAGE_MASK,
            signature_limit: snc::SIGNATURE_LIMIT,
            token_limit: snc::TOKEN_LIMIT,
            input_limit: sc::MAX_INPUT as u32,
            output_limit: sc::MAX_OUTPUT as u32,
            semantics_version: snc::SEMANTICS_VERSION,
            base_commit: sc::COMPILER_COMMIT,
            integration_patch_sha256: UPSTREAM_PATCH_SHA256,
            alignment: 0,
        };
        assert!(valid_native_abi(&nabi));
        nabi.integration_patch_sha256[31] ^= 0xFF;
        assert!(!valid_native_abi(&nabi));
    }
}
