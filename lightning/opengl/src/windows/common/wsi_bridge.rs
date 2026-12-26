// Module: qemu_lightning.opengl.windows.common.wsi_bridge
// Purpose: Pure-Rust native D3D11/DXGI/D3DKMT WSI bridge replacing windows_wsi_bridge.cpp.
// Created: 2026-12-25
// Architecture: Reuses lightning_contracts::allocation::AllocationDesc directly; zero C++.

#![allow(non_camel_case_types, non_snake_case)]

use crate::win_ffi::{sys, to_wide, DWORD, GUID, HANDLE, HMODULE, HRESULT, UINT};
use lightning_contracts::allocation::{
    AllocationDesc, COLOR_BYTES, MAX_ALLOCATION_BYTES, PRIVATE_MAGIC, PRIVATE_VERSION,
    RESOURCE_RGBA8,
};
use std::ffi::c_void;
use std::ptr::{null, null_mut};

const GPU_TIMEOUT_MS: u64 = 10_000;
const MAXIMUM_PRIVATE_BYTES: u32 = 1024 * 1024;
const LOAD_LIBRARY_SEARCH_SYSTEM32: DWORD = 0x0000_0800;

const S_OK: HRESULT = 0;
const S_FALSE: HRESULT = 1;
const E_POINTER: HRESULT = 0x8000_4003u32 as HRESULT;
const E_INVALIDARG: HRESULT = 0x8007_0057u32 as HRESULT;
const E_OUTOFMEMORY: HRESULT = 0x8007_000Eu32 as HRESULT;
const DXGI_ERROR_DEVICE_HUNG: HRESULT = 0x887A_0006u32 as HRESULT;
const HRESULT_PROC_NOT_FOUND: HRESULT = 0x8007_007Fu32 as HRESULT;

const DXGI_FORMAT_R8G8B8A8_UNORM: u32 = 28;
const DXGI_FORMAT_B8G8R8A8_UNORM: u32 = 87;
const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 2;
const DXGI_USAGE_RENDER_TARGET_OUTPUT: u32 = 1 << (1 + 4);
const DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL: u32 = 3;
const DXGI_SCALING_STRETCH: u32 = 0;
const DXGI_ALPHA_MODE_IGNORE: u32 = 3;

const D3D_DRIVER_TYPE_UNKNOWN: u32 = 0;
const D3D11_CREATE_DEVICE_BGRA_SUPPORT: u32 = 0x20;
const D3D11_SDK_VERSION: u32 = 7;
const D3D11_USAGE_DEFAULT: u32 = 0;
const D3D11_BIND_SHADER_RESOURCE: u32 = 0x8;
const D3D11_BIND_RENDER_TARGET: u32 = 0x20;
const D3D11_RESOURCE_MISC_SHARED: u32 = 0x2;
const D3D11_QUERY_EVENT: u32 = 0;
const D3D11_ASYNC_GETDATA_DONOTFLUSH: u32 = 0x1;

const IID_IDXGIFACTORY2: GUID = GUID {
    data1: 0x50c8_3a1c,
    data2: 0xe072,
    data3: 0x4c48,
    data4: [0x87, 0xb0, 0x36, 0x30, 0xfa, 0x36, 0xa6, 0xd0],
};

const IID_ID3D11TEXTURE2D: GUID = GUID {
    data1: 0x6f15_aaf2,
    data2: 0xd208,
    data3: 0x4e89,
    data4: [0x9a, 0xb4, 0x48, 0x95, 0x35, 0xd3, 0x4f, 0x9c],
};

const IID_IDXGI_RESOURCE: GUID = GUID {
    data1: 0x035f_3ab4,
    data2: 0x482e,
    data3: 0x4e50,
    data4: [0xb4, 0x1f, 0x8a, 0x7f, 0x8b, 0xd8, 0x96, 0x0b],
};

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct LUID {
    pub LowPart: u32,
    pub HighPart: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DXGI_SAMPLE_DESC {
    pub Count: u32,
    pub Quality: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DXGI_ADAPTER_DESC1 {
    pub Description: [u16; 128],
    pub VendorId: u32,
    pub DeviceId: u32,
    pub SubSysId: u32,
    pub Revision: u32,
    pub DedicatedVideoMemory: usize,
    pub DedicatedSystemMemory: usize,
    pub SharedSystemMemory: usize,
    pub AdapterLuid: LUID,
    pub Flags: u32,
}

impl Default for DXGI_ADAPTER_DESC1 {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DXGI_SWAP_CHAIN_DESC1 {
    pub Width: u32,
    pub Height: u32,
    pub Format: u32,
    pub Stereo: i32,
    pub SampleDesc: DXGI_SAMPLE_DESC,
    pub BufferUsage: u32,
    pub BufferCount: u32,
    pub Scaling: u32,
    pub SwapEffect: u32,
    pub AlphaMode: u32,
    pub Flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D11_TEXTURE2D_DESC {
    pub Width: u32,
    pub Height: u32,
    pub MipLevels: u32,
    pub ArraySize: u32,
    pub Format: u32,
    pub SampleDesc: DXGI_SAMPLE_DESC,
    pub Usage: u32,
    pub BindFlags: u32,
    pub CPUAccessFlags: u32,
    pub MiscFlags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D11_QUERY_DESC {
    pub Query: u32,
    pub MiscFlags: u32,
}

// D3DKMT ABI structs (WDDM 1.0+ frozen ABI)
pub type D3DKMT_HANDLE = u32;
pub type NTSTATUS = i32;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3DKMT_OPENADAPTERFROMLUID {
    pub AdapterLuid: LUID,
    pub hAdapter: D3DKMT_HANDLE,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3DKMT_CLOSEADAPTER {
    pub hAdapter: D3DKMT_HANDLE,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3DKMT_CREATEDEVICE {
    pub hAdapter: D3DKMT_HANDLE,
    pub Flags: u32,
    pub hDevice: D3DKMT_HANDLE,
    pub pCommandBuffer: *mut c_void,
    pub CommandBufferSize: u32,
    pub pAllocationList: *mut c_void,
    pub AllocationListSize: u32,
    pub pPatchLocationList: *mut c_void,
    pub PatchLocationListSize: u32,
}

impl Default for D3DKMT_CREATEDEVICE {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3DKMT_DESTROYDEVICE {
    pub hDevice: D3DKMT_HANDLE,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3DKMT_QUERYRESOURCEINFO {
    pub hDevice: D3DKMT_HANDLE,
    pub hGlobalShare: D3DKMT_HANDLE,
    pub pPrivateRuntimeData: *mut c_void,
    pub PrivateRuntimeDataSize: u32,
    pub TotalPrivateDriverDataSize: u32,
    pub ResourcePrivateDriverDataSize: u32,
    pub NumAllocations: u32,
}

impl Default for D3DKMT_QUERYRESOURCEINFO {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3DDDI_OPENALLOCATIONINFO {
    pub hAllocation: D3DKMT_HANDLE,
    pub pPrivateDriverData: *const c_void,
    pub PrivateDriverDataSize: u32,
}

impl Default for D3DDDI_OPENALLOCATIONINFO {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3DKMT_OPENRESOURCE {
    pub hDevice: D3DKMT_HANDLE,
    pub hGlobalShare: D3DKMT_HANDLE,
    pub NumAllocations: u32,
    pub pOpenAllocationInfo: *mut D3DDDI_OPENALLOCATIONINFO,
    pub pPrivateRuntimeData: *mut c_void,
    pub PrivateRuntimeDataSize: u32,
    pub pResourcePrivateDriverData: *mut c_void,
    pub ResourcePrivateDriverDataSize: u32,
    pub pTotalPrivateDriverDataBuffer: *mut c_void,
    pub TotalPrivateDriverDataBufferSize: u32,
    pub hResource: D3DKMT_HANDLE,
}

impl Default for D3DKMT_OPENRESOURCE {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3DKMT_DESTROYALLOCATION {
    pub hDevice: D3DKMT_HANDLE,
    pub hResource: D3DKMT_HANDLE,
    pub phAllocationList: *const D3DKMT_HANDLE,
    pub AllocationCount: u32,
}

impl Default for D3DKMT_DESTROYALLOCATION {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

// Minimal COM vtable dispatch helpers (exact verified slot indices for x86 & x64)
unsafe fn com_vtbl_slot(obj: *mut c_void, slot: usize) -> *const c_void {
    let vtbl = *(obj as *const *const *const c_void);
    *vtbl.add(slot)
}

unsafe fn com_release(slot: &mut *mut c_void) {
    if !slot.is_null() {
        let f: unsafe extern "system" fn(*mut c_void) -> u32 =
            std::mem::transmute(com_vtbl_slot(*slot, 2));
        f(*slot);
        *slot = null_mut();
    }
}

unsafe fn com_query_interface(obj: *mut c_void, iid: &GUID, out: &mut *mut c_void) -> HRESULT {
    let f: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT =
        std::mem::transmute(com_vtbl_slot(obj, 0));
    f(obj, iid, out)
}

type FnCreateDxgiFactory1 = unsafe extern "system" fn(*const GUID, *mut *mut c_void) -> HRESULT;
type FnD3d11CreateDevice = unsafe extern "system" fn(
    *mut c_void,
    u32,
    HMODULE,
    u32,
    *const u32,
    u32,
    u32,
    *mut *mut c_void,
    *mut u32,
    *mut *mut c_void,
) -> HRESULT;

type FnD3dkmtOpenAdapterFromLuid = unsafe extern "system" fn(*mut D3DKMT_OPENADAPTERFROMLUID) -> NTSTATUS;
type FnD3dkmtCloseAdapter = unsafe extern "system" fn(*const D3DKMT_CLOSEADAPTER) -> NTSTATUS;
type FnD3dkmtCreateDevice = unsafe extern "system" fn(*mut D3DKMT_CREATEDEVICE) -> NTSTATUS;
type FnD3dkmtDestroyDevice = unsafe extern "system" fn(*const D3DKMT_DESTROYDEVICE) -> NTSTATUS;
type FnD3dkmtQueryResourceInfo = unsafe extern "system" fn(*mut D3DKMT_QUERYRESOURCEINFO) -> NTSTATUS;
type FnD3dkmtOpenResource = unsafe extern "system" fn(*mut D3DKMT_OPENRESOURCE) -> NTSTATUS;
type FnD3dkmtDestroyAllocation = unsafe extern "system" fn(*const D3DKMT_DESTROYALLOCATION) -> NTSTATUS;

struct D3dkmtApi {
    gdi32: HMODULE,
    open_adapter: FnD3dkmtOpenAdapterFromLuid,
    close_adapter: FnD3dkmtCloseAdapter,
    create_device: FnD3dkmtCreateDevice,
    destroy_device: FnD3dkmtDestroyDevice,
    query_resource_info: FnD3dkmtQueryResourceInfo,
    open_resource: FnD3dkmtOpenResource,
    destroy_allocation: FnD3dkmtDestroyAllocation,
}

unsafe fn load_d3dkmt() -> Option<D3dkmtApi> {
    let gdi_w = to_wide("gdi32.dll");
    let gdi32 = sys::LoadLibraryExW(gdi_w.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
    if gdi32.is_null() {
        return None;
    }
    macro_rules! load_fn {
        ($name:literal) => {{
            let p = sys::GetProcAddress(gdi32, $name.as_ptr());
            if p.is_null() {
                sys::FreeLibrary(gdi32);
                return None;
            }
            std::mem::transmute(p)
        }};
    }
    Some(D3dkmtApi {
        gdi32,
        open_adapter: load_fn!(b"D3DKMTOpenAdapterFromLuid\0"),
        close_adapter: load_fn!(b"D3DKMTCloseAdapter\0"),
        create_device: load_fn!(b"D3DKMTCreateDevice\0"),
        destroy_device: load_fn!(b"D3DKMTDestroyDevice\0"),
        query_resource_info: load_fn!(b"D3DKMTQueryResourceInfo\0"),
        open_resource: load_fn!(b"D3DKMTOpenResource\0"),
        destroy_allocation: load_fn!(b"D3DKMTDestroyAllocation\0"),
    })
}

fn ntstatus_to_hr(status: NTSTATUS) -> HRESULT {
    if status < 0 {
        (status as u32 | 0x1000_0000) as HRESULT
    } else {
        S_OK
    }
}

pub fn validate_wsi_extent(width: u32, height: u32, format: u32) -> Result<(), HRESULT> {
    if width == 0
        || height == 0
        || (format != DXGI_FORMAT_B8G8R8A8_UNORM && format != DXGI_FORMAT_R8G8B8A8_UNORM)
    {
        return Err(E_INVALIDARG);
    }
    if (width as u64).saturating_mul(height as u64) > MAX_ALLOCATION_BYTES / (COLOR_BYTES as u64) {
        return Err(E_OUTOFMEMORY);
    }
    Ok(())
}

pub fn validate_wsi_allocation(actual: &AllocationDesc, width: u32, height: u32, format: u32) -> bool {
    actual.magic == PRIVATE_MAGIC
        && actual.version == PRIVATE_VERSION
        && actual.shared_id != 0
        && actual.kind == RESOURCE_RGBA8
        && actual.width == width
        && actual.height == height
        && actual.image_format == format
        && actual.levels == 1
        && actual.layers == 1
}

pub struct QlgWsiBridge {
    d3d11_module: HMODULE,
    dxgi_module: HMODULE,
    d3dkmt: Option<D3dkmtApi>,
    device: *mut c_void,
    context: *mut c_void,
    swapchain: *mut c_void,
    completion: *mut c_void,
    adapter: D3DKMT_HANDLE,
    kernel_device: D3DKMT_HANDLE,
    width: UINT,
    height: UINT,
    format: u32,
}

pub struct QlgWsiImage {
    texture: *mut c_void,
    resource: D3DKMT_HANDLE,
}

#[no_mangle]
pub unsafe extern "C" fn qlg_wsi_destroy(bridge: *mut QlgWsiBridge) {
    if bridge.is_null() {
        return;
    }
    let mut b = Box::from_raw(bridge);
    com_release(&mut b.completion);
    com_release(&mut b.swapchain);
    com_release(&mut b.context);
    com_release(&mut b.device);
    if let Some(ref kmt) = b.d3dkmt {
        if b.kernel_device != 0 {
            let req = D3DKMT_DESTROYDEVICE {
                hDevice: b.kernel_device,
            };
            (kmt.destroy_device)(&req);
        }
        if b.adapter != 0 {
            let req = D3DKMT_CLOSEADAPTER { hAdapter: b.adapter };
            (kmt.close_adapter)(&req);
        }
        sys::FreeLibrary(kmt.gdi32);
    }
    if !b.d3d11_module.is_null() {
        sys::FreeLibrary(b.d3d11_module);
    }
    if !b.dxgi_module.is_null() {
        sys::FreeLibrary(b.dxgi_module);
    }
}

#[no_mangle]
pub unsafe extern "C" fn qlg_wsi_create(
    luid_bytes: *const c_void,
    width: u32,
    height: u32,
    format: u32,
    output: *mut *mut QlgWsiBridge,
) -> i32 {
    if output.is_null() {
        return E_POINTER;
    }
    *output = null_mut();
    if luid_bytes.is_null() {
        return E_INVALIDARG;
    }
    if let Err(hr) = validate_wsi_extent(width, height, format) {
        return hr;
    }

    let dxgi_w = to_wide("dxgi.dll");
    let d3d11_w = to_wide("d3d11.dll");
    let dxgi_module = sys::LoadLibraryExW(dxgi_w.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
    let d3d11_module = sys::LoadLibraryExW(d3d11_w.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
    let d3dkmt = load_d3dkmt();

    let mut bridge = Box::new(QlgWsiBridge {
        d3d11_module,
        dxgi_module,
        d3dkmt,
        device: null_mut(),
        context: null_mut(),
        swapchain: null_mut(),
        completion: null_mut(),
        adapter: 0,
        kernel_device: 0,
        width,
        height,
        format,
    });

    let factory_p = if !bridge.dxgi_module.is_null() {
        sys::GetProcAddress(bridge.dxgi_module, b"CreateDXGIFactory1\0".as_ptr())
    } else {
        null()
    };
    let device_p = if !bridge.d3d11_module.is_null() {
        sys::GetProcAddress(bridge.d3d11_module, b"D3D11CreateDevice\0".as_ptr())
    } else {
        null()
    };
    if factory_p.is_null() || device_p.is_null() || bridge.d3dkmt.is_none() {
        qlg_wsi_destroy(Box::into_raw(bridge));
        return HRESULT_PROC_NOT_FOUND;
    }

    let create_factory: FnCreateDxgiFactory1 = std::mem::transmute(factory_p);
    let create_device: FnD3d11CreateDevice = std::mem::transmute(device_p);
    let mut factory: *mut c_void = null_mut();
    let mut adapter: *mut c_void = null_mut();
    let mut luid = LUID::default();
    std::ptr::copy_nonoverlapping(
        luid_bytes.cast::<u8>(),
        (&mut luid as *mut LUID).cast::<u8>(),
        std::mem::size_of::<LUID>(),
    );

    let mut hr = create_factory(&IID_IDXGIFACTORY2, &mut factory);
    if hr >= 0 {
        let enum_adapters1: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT =
            std::mem::transmute(com_vtbl_slot(factory, 12));
        let mut index = 0u32;
        loop {
            hr = enum_adapters1(factory, index, &mut adapter);
            if hr < 0 {
                break;
            }
            let get_desc1: unsafe extern "system" fn(*mut c_void, *mut DXGI_ADAPTER_DESC1) -> HRESULT =
                std::mem::transmute(com_vtbl_slot(adapter, 10));
            let mut desc = DXGI_ADAPTER_DESC1::default();
            hr = get_desc1(adapter, &mut desc);
            if hr >= 0
                && desc.AdapterLuid.LowPart == luid.LowPart
                && desc.AdapterLuid.HighPart == luid.HighPart
                && (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE) == 0
            {
                break;
            }
            com_release(&mut adapter);
            index += 1;
        }
    }
    if hr >= 0 {
        hr = create_device(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            null_mut(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            null(),
            0,
            D3D11_SDK_VERSION,
            &mut bridge.device,
            null_mut(),
            &mut bridge.context,
        );
    }
    if hr >= 0 {
        let create_sc: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const DXGI_SWAP_CHAIN_DESC1,
            *mut c_void,
            *mut *mut c_void,
        ) -> HRESULT = std::mem::transmute(com_vtbl_slot(factory, 24));
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width,
            Height: height,
            Format: format,
            Stereo: 0,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: 0,
        };
        hr = create_sc(factory, bridge.device, &desc, null_mut(), &mut bridge.swapchain);
    }
    if hr >= 0 {
        let create_query: unsafe extern "system" fn(
            *mut c_void,
            *const D3D11_QUERY_DESC,
            *mut *mut c_void,
        ) -> HRESULT = std::mem::transmute(com_vtbl_slot(bridge.device, 24));
        let desc = D3D11_QUERY_DESC {
            Query: D3D11_QUERY_EVENT,
            MiscFlags: 0,
        };
        hr = create_query(bridge.device, &desc, &mut bridge.completion);
    }
    if hr >= 0 {
        if let Some(ref kmt) = bridge.d3dkmt {
            let mut req = D3DKMT_OPENADAPTERFROMLUID {
                AdapterLuid: luid,
                hAdapter: 0,
            };
            hr = ntstatus_to_hr((kmt.open_adapter)(&mut req));
            if hr >= 0 {
                bridge.adapter = req.hAdapter;
            }
        }
    }
    if hr >= 0 {
        if let Some(ref kmt) = bridge.d3dkmt {
            let mut req = D3DKMT_CREATEDEVICE {
                hAdapter: bridge.adapter,
                ..Default::default()
            };
            hr = ntstatus_to_hr((kmt.create_device)(&mut req));
            if hr >= 0 {
                bridge.kernel_device = req.hDevice;
            }
        }
    }
    com_release(&mut adapter);
    com_release(&mut factory);
    if hr < 0 {
        qlg_wsi_destroy(Box::into_raw(bridge));
        return hr;
    }
    *output = Box::into_raw(bridge);
    S_OK
}

#[no_mangle]
pub unsafe extern "C" fn qlg_wsi_content(bridge: *mut QlgWsiBridge) -> *mut c_void {
    if bridge.is_null() {
        null_mut()
    } else {
        (*bridge).swapchain
    }
}

#[no_mangle]
pub unsafe extern "C" fn qlg_wsi_image_destroy(bridge: *mut QlgWsiBridge, image: *mut QlgWsiImage) {
    if image.is_null() {
        return;
    }
    let mut img = Box::from_raw(image);
    if img.resource != 0 && !bridge.is_null() {
        if let Some(ref kmt) = (*bridge).d3dkmt {
            let req = D3DKMT_DESTROYALLOCATION {
                hDevice: (*bridge).kernel_device,
                hResource: img.resource,
                phAllocationList: null(),
                AllocationCount: 0,
            };
            (kmt.destroy_allocation)(&req);
        }
    }
    com_release(&mut img.texture);
}

#[no_mangle]
pub unsafe extern "C" fn qlg_wsi_image_create(
    bridge: *mut QlgWsiBridge,
    output: *mut *mut QlgWsiImage,
    blob: *mut u32,
) -> i32 {
    if bridge.is_null() || output.is_null() || blob.is_null() {
        return E_INVALIDARG;
    }
    *output = null_mut();
    *blob = 0;
    let b = &*bridge;
    let Some(ref kmt) = b.d3dkmt else {
        return HRESULT_PROC_NOT_FOUND;
    };

    let mut image = Box::new(QlgWsiImage {
        texture: null_mut(),
        resource: 0,
    });
    let desc = D3D11_TEXTURE2D_DESC {
        Width: b.width,
        Height: b.height,
        MipLevels: 1,
        ArraySize: 1,
        Format: b.format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET,
        CPUAccessFlags: 0,
        MiscFlags: D3D11_RESOURCE_MISC_SHARED,
    };
    let create_tex: unsafe extern "system" fn(
        *mut c_void,
        *const D3D11_TEXTURE2D_DESC,
        *const c_void,
        *mut *mut c_void,
    ) -> HRESULT = std::mem::transmute(com_vtbl_slot(b.device, 5));
    let mut hr = create_tex(b.device, &desc, null(), &mut image.texture);

    let mut shared: *mut c_void = null_mut();
    let mut handle: HANDLE = null_mut();
    if hr >= 0 {
        hr = com_query_interface(image.texture, &IID_IDXGI_RESOURCE, &mut shared);
    }
    if hr >= 0 {
        let get_shared: unsafe extern "system" fn(*mut c_void, *mut HANDLE) -> HRESULT =
            std::mem::transmute(com_vtbl_slot(shared, 8));
        hr = get_shared(shared, &mut handle);
    }
    com_release(&mut shared);

    let mut query = D3DKMT_QUERYRESOURCEINFO {
        hDevice: b.kernel_device,
        hGlobalShare: (handle as usize) as D3DKMT_HANDLE,
        ..Default::default()
    };
    if hr >= 0 {
        hr = ntstatus_to_hr((kmt.query_resource_info)(&mut query));
    }
    if hr >= 0
        && (query.NumAllocations != 1
            || query.PrivateRuntimeDataSize > MAXIMUM_PRIVATE_BYTES
            || query.ResourcePrivateDriverDataSize > MAXIMUM_PRIVATE_BYTES
            || query.TotalPrivateDriverDataSize > MAXIMUM_PRIVATE_BYTES)
    {
        hr = E_INVALIDARG;
    }

    let storage_bytes = (query.PrivateRuntimeDataSize as usize)
        + (query.ResourcePrivateDriverDataSize as usize)
        + (query.TotalPrivateDriverDataSize as usize);
    let mut storage = vec![0u8; storage_bytes.max(1)];
    let mut allocation = D3DDDI_OPENALLOCATIONINFO::default();
    if hr >= 0 {
        let mut req = D3DKMT_OPENRESOURCE {
            hDevice: b.kernel_device,
            hGlobalShare: query.hGlobalShare,
            NumAllocations: 1,
            pOpenAllocationInfo: &mut allocation,
            pPrivateRuntimeData: storage.as_mut_ptr().cast::<c_void>(),
            PrivateRuntimeDataSize: query.PrivateRuntimeDataSize,
            pResourcePrivateDriverData: storage
                .as_mut_ptr()
                .add(query.PrivateRuntimeDataSize as usize)
                .cast::<c_void>(),
            ResourcePrivateDriverDataSize: query.ResourcePrivateDriverDataSize,
            pTotalPrivateDriverDataBuffer: storage
                .as_mut_ptr()
                .add(query.PrivateRuntimeDataSize as usize + query.ResourcePrivateDriverDataSize as usize)
                .cast::<c_void>(),
            TotalPrivateDriverDataBufferSize: query.TotalPrivateDriverDataSize,
            hResource: 0,
        };
        hr = ntstatus_to_hr((kmt.open_resource)(&mut req));
        if hr >= 0 {
            image.resource = req.hResource;
        }
    }

    let mut actual = AllocationDesc::default();
    if hr >= 0 {
        let begin = storage.as_ptr() as usize;
        let addr = allocation.pPrivateDriverData as usize;
        let desc_size = std::mem::size_of::<AllocationDesc>();
        if (allocation.PrivateDriverDataSize as usize) != desc_size
            || addr < begin
            || storage_bytes < desc_size
            || addr - begin > storage_bytes - desc_size
        {
            hr = E_INVALIDARG;
        } else {
            std::ptr::copy_nonoverlapping(
                allocation.pPrivateDriverData.cast::<u8>(),
                (&mut actual as *mut AllocationDesc).cast::<u8>(),
                desc_size,
            );
        }
    }
    if hr >= 0 && !validate_wsi_allocation(&actual, b.width, b.height, b.format) {
        hr = E_INVALIDARG;
    }
    if hr < 0 {
        qlg_wsi_image_destroy(bridge, Box::into_raw(image));
        return hr;
    }
    let flush: unsafe extern "system" fn(*mut c_void) =
        std::mem::transmute(com_vtbl_slot(b.context, 111));
    flush(b.context);
    *blob = actual.shared_id;
    *output = Box::into_raw(image);
    S_OK
}

#[no_mangle]
pub unsafe extern "C" fn qlg_wsi_present(
    bridge: *mut QlgWsiBridge,
    image: *mut QlgWsiImage,
    interval: u32,
) -> i32 {
    if bridge.is_null() || image.is_null() || interval > 1 {
        return E_INVALIDARG;
    }
    let b = &*bridge;
    let img = &*image;
    let mut destination: *mut c_void = null_mut();
    let get_buffer: unsafe extern "system" fn(*mut c_void, u32, *const GUID, *mut *mut c_void) -> HRESULT =
        std::mem::transmute(com_vtbl_slot(b.swapchain, 9));
    let mut hr = get_buffer(b.swapchain, 0, &IID_ID3D11TEXTURE2D, &mut destination);
    if hr < 0 {
        return hr;
    }
    let copy_resource: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) =
        std::mem::transmute(com_vtbl_slot(b.context, 47));
    copy_resource(b.context, destination, img.texture);
    com_release(&mut destination);

    let end_query: unsafe extern "system" fn(*mut c_void, *mut c_void) =
        std::mem::transmute(com_vtbl_slot(b.context, 28));
    let flush: unsafe extern "system" fn(*mut c_void) =
        std::mem::transmute(com_vtbl_slot(b.context, 111));
    let get_data: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, u32, u32) -> HRESULT =
        std::mem::transmute(com_vtbl_slot(b.context, 29));
    let removed_reason: unsafe extern "system" fn(*mut c_void) -> HRESULT =
        std::mem::transmute(com_vtbl_slot(b.device, 39));
    let present: unsafe extern "system" fn(*mut c_void, u32, u32) -> HRESULT =
        std::mem::transmute(com_vtbl_slot(b.swapchain, 8));

    end_query(b.context, b.completion);
    flush(b.context);

    let start = sys::GetTickCount() as u64;
    loop {
        hr = get_data(b.context, b.completion, null_mut(), 0, D3D11_ASYNC_GETDATA_DONOTFLUSH);
        if hr != S_FALSE {
            break;
        }
        hr = removed_reason(b.device);
        if hr < 0 {
            return hr;
        }
        let elapsed = (sys::GetTickCount() as u64).wrapping_sub(start) & 0xFFFF_FFFF;
        if elapsed >= GPU_TIMEOUT_MS {
            return DXGI_ERROR_DEVICE_HUNG;
        }
        sys::Sleep(1);
    }
    if hr < 0 {
        return hr;
    }
    hr = removed_reason(b.device);
    if hr < 0 {
        hr
    } else {
        present(b.swapchain, interval, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn dxgi_d3d11_struct_sizes_match_mingw_abi() {
        assert_eq!(size_of::<DXGI_SWAP_CHAIN_DESC1>(), 48);
        assert_eq!(size_of::<D3D11_TEXTURE2D_DESC>(), 44);
        assert_eq!(size_of::<D3D11_QUERY_DESC>(), 8);
        assert_eq!(size_of::<D3DKMT_OPENADAPTERFROMLUID>(), 12);
        assert_eq!(size_of::<D3DKMT_CLOSEADAPTER>(), 4);
        assert_eq!(size_of::<D3DKMT_DESTROYDEVICE>(), 4);
        if size_of::<usize>() == 8 {
            assert_eq!(size_of::<DXGI_ADAPTER_DESC1>(), 312);
            assert_eq!(offset_of!(DXGI_ADAPTER_DESC1, AdapterLuid), 296);
            assert_eq!(offset_of!(DXGI_ADAPTER_DESC1, Flags), 304);
        } else {
            assert_eq!(size_of::<DXGI_ADAPTER_DESC1>(), 296);
            assert_eq!(offset_of!(DXGI_ADAPTER_DESC1, AdapterLuid), 284);
            assert_eq!(offset_of!(DXGI_ADAPTER_DESC1, Flags), 292);
        }
    }

    #[test]
    fn wsi_extent_and_allocation_validators_reject_invalid_inputs() {
        assert!(validate_wsi_extent(1920, 1080, DXGI_FORMAT_B8G8R8A8_UNORM).is_ok());
        assert!(validate_wsi_extent(64, 64, DXGI_FORMAT_R8G8B8A8_UNORM).is_ok());
        assert_eq!(validate_wsi_extent(0, 64, DXGI_FORMAT_B8G8R8A8_UNORM), Err(E_INVALIDARG));
        assert_eq!(validate_wsi_extent(64, 64, 99), Err(E_INVALIDARG));

        let valid = AllocationDesc {
            magic: PRIVATE_MAGIC,
            version: PRIVATE_VERSION,
            width: 320,
            height: 240,
            kind: RESOURCE_RGBA8,
            shared_id: 7,
            image_format: DXGI_FORMAT_B8G8R8A8_UNORM,
            levels: 1,
            layers: 1,
            ..Default::default()
        };
        assert!(validate_wsi_allocation(&valid, 320, 240, DXGI_FORMAT_B8G8R8A8_UNORM));
        let mut bad = valid;
        bad.shared_id = 0;
        assert!(!validate_wsi_allocation(&bad, 320, 240, DXGI_FORMAT_B8G8R8A8_UNORM));
    }
}
