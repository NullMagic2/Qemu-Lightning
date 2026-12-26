//! Module: lightning.direct3d_bridge.win_ffi
//! Purpose: Minimal, ABI-exact Windows COM, DXGI, D3D11, D2D1, DirectComposition,
//! D3D8, D3DKMT, Registry/ACL, and Vulkan FFI declarations with portable Linux stubs.
//! Created: 2026-12-25
//! Architecture: Every COM vtable slot and `#[repr(C)]` struct matches the official
//! Windows SDK / Vulkan 1.3 ABI. Target-independent definitions allow full compilation
//! and ABI layout unit testing on Linux while linking directly to Windows system DLLs
//! when built for `x86_64-pc-windows-*` or `i686-pc-windows-*`.
#![allow(non_camel_case_types, non_snake_case, dead_code)]

use core::ffi::{c_char, c_void};
use core::ptr;

pub type HRESULT = i32;
pub type NTSTATUS = i32;
pub type BOOL = i32;
pub type UINT = u32;
pub type DWORD = u32;
pub type LONG = i32;
pub type ULONG = u32;
pub type WORD = u16;
pub type BYTE = u8;
pub type WCHAR = u16;
pub type HANDLE = *mut c_void;
pub type HMODULE = *mut c_void;
pub type HWND = *mut c_void;
pub type HDC = *mut c_void;
pub type HBITMAP = *mut c_void;
pub type HGDIOBJ = *mut c_void;
pub type HKEY = *mut c_void;
pub type FARPROC = *const c_void;

pub const S_OK: HRESULT = 0;
pub const S_FALSE: HRESULT = 1;
pub const E_FAIL: HRESULT = 0x8000_4005u32 as i32;
pub const E_INVALIDARG: HRESULT = 0x8007_0057u32 as i32;
pub const E_OUTOFMEMORY: HRESULT = 0x8007_000Eu32 as i32;
pub const E_POINTER: HRESULT = 0x8000_4003u32 as i32;
pub const E_NOTIMPL: HRESULT = 0x8000_4001u32 as i32;
pub const E_UNEXPECTED: HRESULT = 0x8000_FFFFu32 as i32;
pub const DXGI_ERROR_NOT_FOUND: HRESULT = 0x887A_0002u32 as i32;
pub const DXGI_ERROR_WAS_STILL_DRAWING: HRESULT = 0x887A_000Au32 as i32;
pub const DXGI_STATUS_OCCLUDED: HRESULT = 0x087A_0001u32 as i32;

#[inline]
pub const fn succeeded(hr: HRESULT) -> bool {
    hr >= 0
}
#[inline]
pub const fn failed(hr: HRESULT) -> bool {
    hr < 0
}
#[inline]
pub const fn hresult_from_win32(err: DWORD) -> HRESULT {
    if (err as i32) <= 0 {
        err as i32
    } else {
        ((err & 0x0000_FFFF) | (7 << 16) | 0x8000_0000) as i32
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

impl GUID {
    pub const fn new(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Self {
        Self {
            data1,
            data2,
            data3,
            data4,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LUID {
    pub low_part: u32,
    pub high_part: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct POINT {
    pub x: LONG,
    pub y: LONG,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RECT {
    pub left: LONG,
    pub top: LONG,
    pub right: LONG,
    pub bottom: LONG,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LARGE_INTEGER {
    pub quad_part: i64,
}

impl LARGE_INTEGER {
    pub const fn low_part(&self) -> u32 {
        (self.quad_part as u64 & 0xFFFF_FFFF) as u32
    }
    pub const fn high_part(&self) -> i32 {
        ((self.quad_part as u64) >> 32) as i32
    }
}

/// Owned COM interface pointer with automatic `Release()` on drop.
#[repr(transparent)]
pub struct ComPtr<T> {
    ptr: *mut T,
}

impl<T> ComPtr<T> {
    pub const fn null() -> Self {
        Self {
            ptr: ptr::null_mut(),
        }
    }
    /// Take ownership of a raw COM pointer returned by a factory/query function.
    ///
    /// # Safety
    /// `ptr` must be null or a valid COM interface pointer whose refcount the caller owns.
    pub unsafe fn from_raw(ptr: *mut T) -> Self {
        Self { ptr }
    }
    pub fn as_ptr(&self) -> *mut T {
        self.ptr
    }
    pub fn is_null(&self) -> bool {
        self.ptr.is_null()
    }
    pub fn as_mut_ptr(&mut self) -> *mut *mut T {
        &mut self.ptr
    }
    pub fn into_raw(self) -> *mut T {
        let p = self.ptr;
        core::mem::forget(self);
        p
    }
    /// Call `IUnknown::QueryInterface`.
    pub fn query_interface<U>(&self, iid: &GUID) -> Result<ComPtr<U>, HRESULT> {
        if self.ptr.is_null() {
            return Err(E_POINTER);
        }
        let mut out: *mut c_void = ptr::null_mut();
        let hr = unsafe {
            let vtbl = *(self.ptr as *const *const IUnknownVtbl);
            ((*vtbl).query_interface)(self.ptr as *mut c_void, iid, &mut out)
        };
        if succeeded(hr) && !out.is_null() {
            Ok(unsafe { ComPtr::from_raw(out as *mut U) })
        } else {
            Err(if failed(hr) { hr } else { E_POINTER })
        }
    }
}

impl<T> Drop for ComPtr<T> {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                let vtbl = *(self.ptr as *const *const IUnknownVtbl);
                ((*vtbl).release)(self.ptr as *mut c_void);
            }
            self.ptr = ptr::null_mut();
        }
    }
}

#[repr(C)]
pub struct IUnknownVtbl {
    pub query_interface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    pub add_ref: unsafe extern "system" fn(*mut c_void) -> ULONG,
    pub release: unsafe extern "system" fn(*mut c_void) -> ULONG,
}

#[repr(C)]
pub struct IUnknown {
    pub lpVtbl: *const IUnknownVtbl,
}

/// Dispatch a COM method at fixed vtable slot index without duplicating massive full vtable structs.
///
/// # Safety
/// Caller must ensure `obj` is a valid non-null COM interface pointer and `SLOT` matches the
/// exact ABI vtable slot with signature `F`.
#[inline]
pub unsafe fn com_vtbl_slot<F: Copy>(obj: *mut c_void, slot: usize) -> F {
    let vtbl = *(obj as *const *const *const c_void);
    let entry = *vtbl.add(slot);
    core::mem::transmute_copy(&entry)
}

// --- Interface IIDs (verified against official Windows SDK headers) ---
pub const IID_IDXGI_FACTORY1: GUID = GUID::new(
    0x770a_ae78,
    0xf26f,
    0x4dba,
    [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
);
pub const IID_IDXGI_DEVICE: GUID = GUID::new(
    0x54ec_77fa,
    0x1377,
    0x44e6,
    [0x8c, 0x32, 0x88, 0xfd, 0x5f, 0x44, 0xc8, 0x4c],
);
pub const IID_IDXGI_SURFACE: GUID = GUID::new(
    0xcafc_b56c,
    0x6ac3,
    0x4889,
    [0xbf, 0x47, 0x9e, 0x23, 0xbb, 0xd2, 0x60, 0xec],
);
pub const IID_ID3D11_TEXTURE2D: GUID = GUID::new(
    0x6f15_aaf2,
    0xd208,
    0x4e89,
    [0x9a, 0xb4, 0x48, 0x95, 0x35, 0xd3, 0x4f, 0x9c],
);
pub const IID_IDCOMPOSITION_DEVICE: GUID = GUID::new(
    0xc37e_a93a,
    0xe7aa,
    0x450d,
    [0xb1, 0x6f, 0x97, 0x46, 0xcb, 0x04, 0x07, 0xf3],
);
pub const IID_IDCOMPOSITION_DESKTOP_DEVICE: GUID = GUID::new(
    0x5f46_33fe,
    0x1e08,
    0x4cb8,
    [0x8c, 0x75, 0xce, 0x24, 0x33, 0x3f, 0x56, 0x02],
);
pub const IID_ID2D1_FACTORY1: GUID = GUID::new(
    0xbb12_d362,
    0xdaee,
    0x4b9a,
    [0xaa, 0x1d, 0x14, 0xba, 0x40, 0x1c, 0xfa, 0x1f],
);
pub const IID_ID2D1_DEVICE_CONTEXT: GUID = GUID::new(
    0xe8f7_fe7a,
    0x191c,
    0x466d,
    [0xad, 0x95, 0x97, 0x56, 0x78, 0xbd, 0xa9, 0x98],
);
pub const IID_ID2D1_BITMAP1: GUID = GUID::new(
    0xa898_a84c,
    0x3873,
    0x4588,
    [0xb0, 0x8b, 0xeb, 0xbf, 0x97, 0x8d, 0xf0, 0x41],
);
pub const IID_IDXGI_RESOURCE: GUID = GUID::new(
    0x035f_3ab4,
    0x482e,
    0x4e50,
    [0xb4, 0x1f, 0x8a, 0x7f, 0x8b, 0xd8, 0x96, 0x0b],
);
pub const IID_IDXGI_RESOURCE1: GUID = GUID::new(
    0x3096_1379,
    0x4609,
    0x4a41,
    [0x99, 0x8e, 0x54, 0xfe, 0x56, 0x7e, 0xe0, 0xc1],
);
pub const IID_IDXGI_KEYED_MUTEX: GUID = GUID::new(
    0x9d8e_1289,
    0xd7b3,
    0x465f,
    [0x81, 0x26, 0x25, 0x0e, 0x34, 0x9a, 0xf8, 0x5d],
);
pub const IID_IDXGI_FACTORY2: GUID = GUID::new(
    0x50c8_3a1c,
    0xe072,
    0x4c48,
    [0x87, 0xb0, 0x36, 0x30, 0xfa, 0x36, 0xa6, 0xd0],
);
pub const IID_IDXGI_SWAP_CHAIN2: GUID = GUID::new(
    0xa8be_2ac4,
    0x199f,
    0x4946,
    [0xb3, 0x31, 0x79, 0x59, 0x9f, 0xb9, 0x8d, 0xe7],
);
pub const IID_ID3D11_DEVICE1: GUID = GUID::new(
    0xa04b_fb29,
    0x08ef,
    0x43d6,
    [0xa4, 0x9c, 0xa9, 0xbd, 0xbd, 0xcb, 0xe6, 0x86],
);

// --- Opaque COM marker types ---
macro_rules! com_interface {
    ($($name:ident),* $(,)?) => {
        $(
            #[repr(C)]
            pub struct $name {
                pub lpVtbl: *const IUnknownVtbl,
            }
        )*
    };
}

com_interface!(
    IDXGIFactory1,
    IDXGIFactory2,
    IDXGIAdapter,
    IDXGIAdapter1,
    IDXGISwapChain,
    IDXGISwapChain1,
    IDXGISwapChain2,
    IDXGIDevice,
    IDXGISurface,
    IDXGIResource,
    IDXGIResource1,
    IDXGIKeyedMutex,
    ID3D11Device,
    ID3D11Device1,
    ID3D11DeviceContext,
    ID3D11Resource,
    ID3D11Buffer,
    ID3D11Texture2D,
    ID3D11RenderTargetView,
    ID3D11ShaderResourceView,
    ID3D11InputLayout,
    ID3D11VertexShader,
    ID3D11PixelShader,
    ID3D11RasterizerState,
    ID3D11SamplerState,
    ID3D11Query,
    ID3DBlob,
    IDCompositionDevice,
    IDCompositionDesktopDevice,
    IDCompositionSurfaceFactory,
    IDCompositionSurface,
    IDCompositionVirtualSurface,
    IDCompositionTarget,
    IDCompositionVisual,
    IDCompositionTranslateTransform,
    IDCompositionScaleTransform,
    IDCompositionRotateTransform,
    IDCompositionEffectGroup,
    ID2D1Factory1,
    ID2D1Device,
    ID2D1DeviceContext,
    ID2D1SolidColorBrush,
    ID2D1Image,
    ID2D1Bitmap1,
    IDirect3D8,
    IDirect3DDevice8,
    IDirect3DSurface8,
);

// --- DXGI & D3D11 constants and structs ---
pub const DXGI_FORMAT_UNKNOWN: u32 = 0;
pub const DXGI_FORMAT_R32G32B32A32_FLOAT: u32 = 2;
pub const DXGI_FORMAT_R16G16B16A16_FLOAT: u32 = 10;
pub const DXGI_FORMAT_R8G8B8A8_UNORM: u32 = 28;
pub const DXGI_FORMAT_R32_FLOAT: u32 = 41;
pub const DXGI_FORMAT_R16_UINT: u32 = 57;
pub const DXGI_FORMAT_R8_UNORM: u32 = 61;
pub const DXGI_FORMAT_A8_UNORM: u32 = 65;
pub const DXGI_FORMAT_B8G8R8A8_UNORM: u32 = 87;

pub const DXGI_ALPHA_MODE_PREMULTIPLIED: u32 = 1;
pub const DXGI_USAGE_RENDER_TARGET_OUTPUT: u32 = 0x20;
pub const DXGI_SWAP_EFFECT_DISCARD: u32 = 0;
pub const DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL: u32 = 3;
pub const DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT: u32 = 0x40;
pub const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 2;
pub const DXGI_SHARED_RESOURCE_READ: DWORD = 0x8000_0000;
pub const DXGI_SHARED_RESOURCE_WRITE: DWORD = 1;

pub const D3D_DRIVER_TYPE_UNKNOWN: u32 = 0;
pub const D3D_DRIVER_TYPE_HARDWARE: u32 = 1;
pub const D3D_DRIVER_TYPE_WARP: u32 = 5;
pub const D3D_FEATURE_LEVEL_10_0: u32 = 0xa000;
pub const D3D_FEATURE_LEVEL_10_1: u32 = 0xa100;
pub const D3D_FEATURE_LEVEL_11_0: u32 = 0xb000;
pub const D3D11_SDK_VERSION: u32 = 7;
pub const D3D11_CREATE_DEVICE_SINGLETHREADED: u32 = 0x1;
pub const D3D11_CREATE_DEVICE_BGRA_SUPPORT: u32 = 0x20;
pub const D3D11_CREATE_DEVICE_VIDEO_SUPPORT: u32 = 0x800;

pub const D3D11_RESOURCE_MISC_SHARED: u32 = 0x2;
pub const D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX: u32 = 0x100;
pub const D3D11_RESOURCE_MISC_SHARED_NTHANDLE: u32 = 0x800;

pub const D3D11_USAGE_DEFAULT: u32 = 0;
pub const D3D11_USAGE_IMMUTABLE: u32 = 1;
pub const D3D11_USAGE_DYNAMIC: u32 = 2;
pub const D3D11_USAGE_STAGING: u32 = 3;

pub const D3D11_BIND_VERTEX_BUFFER: u32 = 0x1;
pub const D3D11_BIND_INDEX_BUFFER: u32 = 0x2;
pub const D3D11_BIND_CONSTANT_BUFFER: u32 = 0x4;
pub const D3D11_BIND_SHADER_RESOURCE: u32 = 0x8;
pub const D3D11_BIND_RENDER_TARGET: u32 = 0x20;

pub const D3D11_CPU_ACCESS_WRITE: u32 = 0x10000;
pub const D3D11_CPU_ACCESS_READ: u32 = 0x20000;

pub const D3D11_MAP_READ: u32 = 1;
pub const D3D11_MAP_WRITE: u32 = 2;
pub const D3D11_MAP_READ_WRITE: u32 = 3;
pub const D3D11_MAP_WRITE_DISCARD: u32 = 4;
pub const D3D11_MAP_WRITE_NO_OVERWRITE: u32 = 5;
pub const D3D11_MAP_FLAG_DO_NOT_WAIT: u32 = 0x100000;

pub const D3D11_FILL_SOLID: u32 = 3;
pub const D3D11_CULL_NONE: u32 = 1;
pub const D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST: u32 = 4;
pub const D3D11_INPUT_PER_VERTEX_DATA: u32 = 0;
pub const D3D11_STANDARD_MULTISAMPLE_PATTERN: u32 = 0xFFFF_FFFF;

pub const D3D11_FILTER_MIN_MAG_MIP_LINEAR: u32 = 0x15;
pub const D3D11_TEXTURE_ADDRESS_WRAP: u32 = 1;
pub const D3D11_COMPARISON_NEVER: u32 = 1;

pub const D3D11_QUERY_EVENT: u32 = 0;
pub const D3D11_ASYNC_GETDATA_DONOTFLUSH: u32 = 1;
pub const D3DCOMPILE_ENABLE_STRICTNESS: u32 = 1 << 11;

pub const D2D1_FACTORY_TYPE_SINGLE_THREADED: u32 = 0;
pub const D2D1_ANTIALIAS_MODE_ALIASED: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DXGI_ADAPTER_DESC1 {
    pub Description: [WCHAR; 128],
    pub VendorId: UINT,
    pub DeviceId: UINT,
    pub SubSysId: UINT,
    pub Revision: UINT,
    pub DedicatedVideoMemory: usize,
    pub DedicatedSystemMemory: usize,
    pub SharedSystemMemory: usize,
    pub AdapterLuid: LUID,
    pub Flags: UINT,
}

impl Default for DXGI_ADAPTER_DESC1 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DXGI_RATIONAL {
    pub Numerator: UINT,
    pub Denominator: UINT,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DXGI_MODE_DESC {
    pub Width: UINT,
    pub Height: UINT,
    pub RefreshRate: DXGI_RATIONAL,
    pub Format: UINT,
    pub ScanlineOrdering: UINT,
    pub Scaling: UINT,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DXGI_SAMPLE_DESC {
    pub Count: UINT,
    pub Quality: UINT,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DXGI_SWAP_CHAIN_DESC {
    pub BufferDesc: DXGI_MODE_DESC,
    pub SampleDesc: DXGI_SAMPLE_DESC,
    pub BufferUsage: UINT,
    pub BufferCount: UINT,
    pub OutputWindow: HWND,
    pub Windowed: BOOL,
    pub SwapEffect: UINT,
    pub Flags: UINT,
}

impl Default for DXGI_SWAP_CHAIN_DESC {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D11_BUFFER_DESC {
    pub ByteWidth: UINT,
    pub Usage: UINT,
    pub BindFlags: UINT,
    pub CPUAccessFlags: UINT,
    pub MiscFlags: UINT,
    pub StructureByteStride: UINT,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D11_TEXTURE2D_DESC {
    pub Width: UINT,
    pub Height: UINT,
    pub MipLevels: UINT,
    pub ArraySize: UINT,
    pub Format: UINT,
    pub SampleDesc: DXGI_SAMPLE_DESC,
    pub Usage: UINT,
    pub BindFlags: UINT,
    pub CPUAccessFlags: UINT,
    pub MiscFlags: UINT,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D11_SUBRESOURCE_DATA {
    pub pSysMem: *const c_void,
    pub SysMemPitch: UINT,
    pub SysMemSlicePitch: UINT,
}

impl Default for D3D11_SUBRESOURCE_DATA {
    fn default() -> Self {
        Self {
            pSysMem: ptr::null(),
            SysMemPitch: 0,
            SysMemSlicePitch: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D11_MAPPED_SUBRESOURCE {
    pub pData: *mut c_void,
    pub RowPitch: UINT,
    pub DepthPitch: UINT,
}

impl Default for D3D11_MAPPED_SUBRESOURCE {
    fn default() -> Self {
        Self {
            pData: ptr::null_mut(),
            RowPitch: 0,
            DepthPitch: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D11_BOX {
    pub left: UINT,
    pub top: UINT,
    pub front: UINT,
    pub right: UINT,
    pub bottom: UINT,
    pub back: UINT,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D11_INPUT_ELEMENT_DESC {
    pub SemanticName: *const c_char,
    pub SemanticIndex: UINT,
    pub Format: UINT,
    pub InputSlot: UINT,
    pub AlignedByteOffset: UINT,
    pub InputSlotClass: UINT,
    pub InstanceDataStepRate: UINT,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D11_RASTERIZER_DESC {
    pub FillMode: UINT,
    pub CullMode: UINT,
    pub FrontCounterClockwise: BOOL,
    pub DepthBias: i32,
    pub DepthBiasClamp: f32,
    pub SlopeScaledDepthBias: f32,
    pub DepthClipEnable: BOOL,
    pub ScissorEnable: BOOL,
    pub MultisampleEnable: BOOL,
    pub AntialiasedLineEnable: BOOL,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D11_SAMPLER_DESC {
    pub Filter: UINT,
    pub AddressU: UINT,
    pub AddressV: UINT,
    pub AddressW: UINT,
    pub MipLODBias: f32,
    pub MaxAnisotropy: UINT,
    pub ComparisonFunc: UINT,
    pub BorderColor: [f32; 4],
    pub MinLOD: f32,
    pub MaxLOD: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D11_VIEWPORT {
    pub TopLeftX: f32,
    pub TopLeftY: f32,
    pub Width: f32,
    pub Height: f32,
    pub MinDepth: f32,
    pub MaxDepth: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3D11_QUERY_DESC {
    pub Query: UINT,
    pub MiscFlags: UINT,
}

// --- D2D1 & DirectComposition structs ---
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D2D1_FACTORY_OPTIONS {
    pub debugLevel: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D2D1_COLOR_F {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D2D1_RECT_F {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D2D1_MATRIX_3X2_F {
    pub m11: f32,
    pub m12: f32,
    pub m21: f32,
    pub m22: f32,
    pub dx: f32,
    pub dy: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DCOMPOSITION_FRAME_STATISTICS {
    pub lastFrameTime: LARGE_INTEGER,
    pub currentCompositionRate: DXGI_RATIONAL,
    pub currentTime: LARGE_INTEGER,
    pub timeFrequency: LARGE_INTEGER,
    pub nextEstimatedFrameTime: LARGE_INTEGER,
}

// --- D3D8 structs and constants ---
pub const D3D_SDK_VERSION_8: UINT = 220;
pub const D3DADAPTER_DEFAULT: UINT = 0;
pub const D3DDEVTYPE_HAL: UINT = 1;
pub const D3DCREATE_SOFTWARE_VERTEXPROCESSING: DWORD = 0x20;
pub const D3DSWAPEFFECT_DISCARD: UINT = 1;
pub const D3DFMT_X8R8G8B8: UINT = 22;
pub const D3DFMT_A8R8G8B8: UINT = 21;
pub const D3DBACKBUFFER_TYPE_MONO: UINT = 0;
pub const D3DCLEAR_TARGET: DWORD = 1;
pub const D3DRS_CULLMODE: DWORD = 22;
pub const D3DRS_LIGHTING: DWORD = 137;
pub const D3DCULL_NONE: DWORD = 1;
pub const D3DFVF_XYZRHW: DWORD = 0x0004;
pub const D3DFVF_DIFFUSE: DWORD = 0x0040;
pub const D3DPT_TRIANGLELIST: UINT = 4;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3DPRESENT_PARAMETERS8 {
    pub BackBufferWidth: UINT,
    pub BackBufferHeight: UINT,
    pub BackBufferFormat: UINT,
    pub BackBufferCount: UINT,
    pub MultiSampleType: UINT,
    pub SwapEffect: UINT,
    pub hDeviceWindow: HWND,
    pub Windowed: BOOL,
    pub EnableAutoDepthStencil: BOOL,
    pub AutoDepthStencilFormat: UINT,
    pub Flags: DWORD,
    pub FullScreen_RefreshRateInHz: UINT,
    pub FullScreen_PresentationInterval: UINT,
}

impl Default for D3DPRESENT_PARAMETERS8 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3DLOCKED_RECT {
    pub Pitch: i32,
    pub pBits: *mut c_void,
}

impl Default for D3DLOCKED_RECT {
    fn default() -> Self {
        Self {
            Pitch: 0,
            pBits: ptr::null_mut(),
        }
    }
}

// --- D3DKMT structs (from d3dkmthk.h) ---
pub const KMTQAITYPE_UMDRIVERPRIVATE: u32 = 0;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3DKMT_OPENADAPTERFROMLUID {
    pub AdapterLuid: LUID,
    pub hAdapter: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3DKMT_QUERYADAPTERINFO {
    pub hAdapter: u32,
    pub Type: u32,
    pub pPrivateDriverData: *mut c_void,
    pub PrivateDriverDataSize: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3DKMT_CLOSEADAPTER {
    pub hAdapter: u32,
}

// --- Win32 windowing & GDI structs ---
pub const WS_OVERLAPPEDWINDOW: DWORD = 0x00CF_0000;
pub const WS_POPUP: DWORD = 0x8000_0000;
pub const WS_VISIBLE: DWORD = 0x1000_0000;
pub const WS_EX_TOPMOST: DWORD = 0x0000_0008;
pub const WS_EX_NOREDIRECTIONBITMAP: DWORD = 0x0020_0000;
pub const WS_EX_NOACTIVATE: DWORD = 0x0800_0000;
pub const CW_USEDEFAULT: i32 = 0x8000_0000u32 as i32;
pub const SW_SHOWNOACTIVATE: i32 = 4;
pub const WM_PAINT: UINT = 0x000F;
pub const PM_REMOVE: UINT = 0x0001;
pub const BI_RGB: DWORD = 0;
pub const DIB_RGB_COLORS: UINT = 0;
pub const SRCCOPY: DWORD = 0x00CC_0020;
pub const CAPTUREBLT: DWORD = 0x4000_0000;
pub const LOAD_WITH_ALTERED_SEARCH_PATH: DWORD = 0x0000_0008;

pub type WNDPROC = unsafe extern "system" fn(HWND, UINT, usize, isize) -> isize;

#[repr(C)]
pub struct WNDCLASSW {
    pub style: UINT,
    pub lpfnWndProc: WNDPROC,
    pub cbClsExtra: i32,
    pub cbWndExtra: i32,
    pub hInstance: HMODULE,
    pub hIcon: HANDLE,
    pub hCursor: HANDLE,
    pub hbrBackground: HANDLE,
    pub lpszMenuName: *const WCHAR,
    pub lpszClassName: *const WCHAR,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: UINT,
    pub wParam: usize,
    pub lParam: isize,
    pub time: DWORD,
    pub pt: POINT,
}

impl Default for MSG {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PAINTSTRUCT {
    pub hdc: HDC,
    pub fErase: BOOL,
    pub rcPaint: RECT,
    pub fRestore: BOOL,
    pub fIncUpdate: BOOL,
    pub rgbReserved: [BYTE; 32],
}

impl Default for PAINTSTRUCT {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct BITMAPINFOHEADER {
    pub biSize: DWORD,
    pub biWidth: LONG,
    pub biHeight: LONG,
    pub biPlanes: WORD,
    pub biBitCount: WORD,
    pub biCompression: DWORD,
    pub biSizeImage: DWORD,
    pub biXPelsPerMeter: LONG,
    pub biYPelsPerMeter: LONG,
    pub biClrUsed: DWORD,
    pub biClrImportant: DWORD,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct BITMAPINFO {
    pub bmiHeader: BITMAPINFOHEADER,
    pub bmiColors: [u32; 1],
}

// --- Vulkan 1.3 ABI constants & structs (from vulkan_core.h) ---
pub type VkBool32 = u32;
pub type VkResult = i32;
pub type VkFlags = u32;
pub type VkInstance = *mut c_void;
pub type VkPhysicalDevice = *mut c_void;
pub type PFN_vkVoidFunction = *const c_void;
pub type PFN_vkGetInstanceProcAddr =
    unsafe extern "system" fn(VkInstance, *const c_char) -> PFN_vkVoidFunction;

pub const VK_SUCCESS: VkResult = 0;
pub const VK_TRUE: VkBool32 = 1;
pub const VK_MAX_PHYSICAL_DEVICE_NAME_SIZE: usize = 256;
pub const VK_MAX_EXTENSION_NAME_SIZE: usize = 256;
pub const VK_UUID_SIZE: usize = 16;
pub const VK_LUID_SIZE: usize = 8;
pub const VK_QUEUE_GRAPHICS_BIT: VkFlags = 0x1;

pub const VK_STRUCTURE_TYPE_APPLICATION_INFO: u32 = 0;
pub const VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO: u32 = 1;
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2: u32 = 1000059000;
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2: u32 = 1000059001;
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ID_PROPERTIES: u32 = 1000071004;
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES: u32 = 49;
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES: u32 = 51;
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES: u32 = 53;
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ROBUSTNESS_2_FEATURES_EXT: u32 = 1000286000;
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MAINTENANCE_5_FEATURES_KHR: u32 = 1000470000;
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MAINTENANCE_6_FEATURES_KHR: u32 = 1000545000;
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DEPTH_CLIP_ENABLE_FEATURES_EXT: u32 = 1000102000;
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_TRANSFORM_FEEDBACK_FEATURES_EXT: u32 = 1000028000;
pub const VK_STRUCTURE_TYPE_DIRECT_DRIVER_LOADING_INFO_LUNARG: u32 = 1000459000;
pub const VK_STRUCTURE_TYPE_DIRECT_DRIVER_LOADING_LIST_LUNARG: u32 = 1000459001;
pub const VK_DIRECT_DRIVER_LOADING_MODE_EXCLUSIVE_LUNARG: u32 = 0;

#[repr(C)]
pub struct VkApplicationInfo {
    pub sType: u32,
    pub pNext: *const c_void,
    pub pApplicationName: *const c_char,
    pub applicationVersion: u32,
    pub pEngineName: *const c_char,
    pub engineVersion: u32,
    pub apiVersion: u32,
}

#[repr(C)]
pub struct VkInstanceCreateInfo {
    pub sType: u32,
    pub pNext: *const c_void,
    pub flags: VkFlags,
    pub pApplicationInfo: *const VkApplicationInfo,
    pub enabledLayerCount: u32,
    pub ppEnabledLayerNames: *const *const c_char,
    pub enabledExtensionCount: u32,
    pub ppEnabledExtensionNames: *const *const c_char,
}

#[repr(C)]
pub struct VkDirectDriverLoadingInfoLUNARG {
    pub sType: u32,
    pub pNext: *mut c_void,
    pub flags: VkFlags,
    pub pfnGetInstanceProcAddr: PFN_vkGetInstanceProcAddr,
}

#[repr(C)]
pub struct VkDirectDriverLoadingListLUNARG {
    pub sType: u32,
    pub pNext: *const c_void,
    pub mode: u32,
    pub driverCount: u32,
    pub pDrivers: *const VkDirectDriverLoadingInfoLUNARG,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VkExtensionProperties {
    pub extensionName: [c_char; VK_MAX_EXTENSION_NAME_SIZE],
    pub specVersion: u32,
}

impl Default for VkExtensionProperties {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VkExtent3D {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VkQueueFamilyProperties {
    pub queueFlags: VkFlags,
    pub queueCount: u32,
    pub timestampValidBits: u32,
    pub minImageTransferGranularity: VkExtent3D,
}

/// Complete `VkPhysicalDeviceLimits` (exact Vulkan 1.3 layout, 504 bytes, 8-byte aligned due to VkDeviceSize fields).
#[repr(C, align(8))]
#[derive(Clone, Copy)]
pub struct VkPhysicalDeviceLimits {
    pub maxImageDimension1D: u32,
    pub maxImageDimension2D: u32,
    pub maxImageDimension3D: u32,
    pub maxImageDimensionCube: u32,
    pub maxImageArrayLayers: u32,
    pub maxTexelBufferElements: u32,
    pub maxUniformBufferRange: u32,
    pub maxStorageBufferRange: u32,
    pub maxPushConstantsSize: u32,
    pub _rest: [u8; 504 - 36],
}

impl Default for VkPhysicalDeviceLimits {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VkPhysicalDeviceSparseProperties {
    pub residencyStandard2DBlockShape: VkBool32,
    pub residencyStandard2DMultisampleBlockShape: VkBool32,
    pub residencyStandard3DBlockShape: VkBool32,
    pub residencyAlignedMipSize: VkBool32,
    pub residencyNonResidentStrict: VkBool32,
}

impl Default for VkPhysicalDeviceSparseProperties {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VkPhysicalDeviceProperties {
    pub apiVersion: u32,
    pub driverVersion: u32,
    pub vendorID: u32,
    pub deviceID: u32,
    pub deviceType: u32,
    pub deviceName: [c_char; VK_MAX_PHYSICAL_DEVICE_NAME_SIZE],
    pub pipelineCacheUUID: [u8; VK_UUID_SIZE],
    pub limits: VkPhysicalDeviceLimits,
    pub sparseProperties: VkPhysicalDeviceSparseProperties,
}

impl Default for VkPhysicalDeviceProperties {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}

#[repr(C)]
pub struct VkPhysicalDeviceProperties2 {
    pub sType: u32,
    pub pNext: *mut c_void,
    pub properties: VkPhysicalDeviceProperties,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VkPhysicalDeviceIDProperties {
    pub sType: u32,
    pub pNext: *mut c_void,
    pub deviceUUID: [u8; VK_UUID_SIZE],
    pub driverUUID: [u8; VK_UUID_SIZE],
    pub deviceLUID: [u8; VK_LUID_SIZE],
    pub deviceNodeMask: u32,
    pub deviceLUIDValid: VkBool32,
}

impl Default for VkPhysicalDeviceIDProperties {
    fn default() -> Self {
        Self {
            sType: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ID_PROPERTIES,
            pNext: ptr::null_mut(),
            deviceUUID: [0; VK_UUID_SIZE],
            driverUUID: [0; VK_UUID_SIZE],
            deviceLUID: [0; VK_LUID_SIZE],
            deviceNodeMask: 0,
            deviceLUIDValid: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VkPhysicalDeviceFeatures {
    pub robustBufferAccess: VkBool32,
    pub fullDrawIndexUint32: VkBool32,
    pub imageCubeArray: VkBool32,
    pub independentBlend: VkBool32,
    pub geometryShader: VkBool32,
    pub tessellationShader: VkBool32,
    pub sampleRateShading: VkBool32,
    pub dualSrcBlend: VkBool32,
    pub logicOp: VkBool32,
    pub multiDrawIndirect: VkBool32,
    pub drawIndirectFirstInstance: VkBool32,
    pub depthClamp: VkBool32,
    pub depthBiasClamp: VkBool32,
    pub fillModeNonSolid: VkBool32,
    pub depthBounds: VkBool32,
    pub wideLines: VkBool32,
    pub largePoints: VkBool32,
    pub alphaToOne: VkBool32,
    pub multiViewport: VkBool32,
    pub samplerAnisotropy: VkBool32,
    pub textureCompressionETC2: VkBool32,
    pub textureCompressionASTC_LDR: VkBool32,
    pub textureCompressionBC: VkBool32,
    pub occlusionQueryPrecise: VkBool32,
    pub pipelineStatisticsQuery: VkBool32,
    pub vertexPipelineStoresAndAtomics: VkBool32,
    pub fragmentStoresAndAtomics: VkBool32,
    pub shaderTessellationAndGeometryPointSize: VkBool32,
    pub shaderImageGatherExtended: VkBool32,
    pub shaderStorageImageExtendedFormats: VkBool32,
    pub shaderStorageImageMultisample: VkBool32,
    pub shaderStorageImageReadWithoutFormat: VkBool32,
    pub shaderStorageImageWriteWithoutFormat: VkBool32,
    pub shaderUniformBufferArrayDynamicIndexing: VkBool32,
    pub shaderSampledImageArrayDynamicIndexing: VkBool32,
    pub shaderStorageBufferArrayDynamicIndexing: VkBool32,
    pub shaderStorageImageArrayDynamicIndexing: VkBool32,
    pub shaderClipDistance: VkBool32,
    pub shaderCullDistance: VkBool32,
    pub shaderFloat64: VkBool32,
    pub shaderInt64: VkBool32,
    pub shaderInt16: VkBool32,
    pub shaderResourceResidency: VkBool32,
    pub shaderResourceMinLod: VkBool32,
    pub sparseBinding: VkBool32,
    pub sparseResidencyBuffer: VkBool32,
    pub sparseResidencyImage2D: VkBool32,
    pub sparseResidencyImage3D: VkBool32,
    pub sparseResidency2Samples: VkBool32,
    pub sparseResidency4Samples: VkBool32,
    pub sparseResidency8Samples: VkBool32,
    pub sparseResidency16Samples: VkBool32,
    pub sparseResidencyAliased: VkBool32,
    pub variableMultisampleRate: VkBool32,
    pub inheritedQueries: VkBool32,
}

#[repr(C)]
pub struct VkPhysicalDeviceFeatures2 {
    pub sType: u32,
    pub pNext: *mut c_void,
    pub features: VkPhysicalDeviceFeatures,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VkPhysicalDeviceVulkan11Features {
    pub sType: u32,
    pub pNext: *mut c_void,
    pub storageBuffer16BitAccess: VkBool32,
    pub uniformAndStorageBuffer16BitAccess: VkBool32,
    pub storagePushConstant16: VkBool32,
    pub storageInputOutput16: VkBool32,
    pub multiview: VkBool32,
    pub multiviewGeometryShader: VkBool32,
    pub multiviewTessellationShader: VkBool32,
    pub variablePointersStorageBuffer: VkBool32,
    pub variablePointers: VkBool32,
    pub protectedMemory: VkBool32,
    pub samplerYcbcrConversion: VkBool32,
    pub shaderDrawParameters: VkBool32,
}

impl Default for VkPhysicalDeviceVulkan11Features {
    fn default() -> Self {
        let mut s: Self = unsafe { core::mem::zeroed() };
        s.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES;
        s
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VkPhysicalDeviceVulkan12Features {
    pub sType: u32,
    pub pNext: *mut c_void,
    pub samplerMirrorClampToEdge: VkBool32,
    pub drawIndirectCount: VkBool32,
    pub storageBuffer8BitAccess: VkBool32,
    pub uniformAndStorageBuffer8BitAccess: VkBool32,
    pub storagePushConstant8: VkBool32,
    pub shaderBufferInt64Atomics: VkBool32,
    pub shaderSharedInt64Atomics: VkBool32,
    pub shaderFloat16: VkBool32,
    pub shaderInt8: VkBool32,
    pub descriptorIndexing: VkBool32,
    pub shaderInputAttachmentArrayDynamicIndexing: VkBool32,
    pub shaderUniformTexelBufferArrayDynamicIndexing: VkBool32,
    pub shaderStorageTexelBufferArrayDynamicIndexing: VkBool32,
    pub shaderUniformBufferArrayNonUniformIndexing: VkBool32,
    pub shaderSampledImageArrayNonUniformIndexing: VkBool32,
    pub shaderStorageBufferArrayNonUniformIndexing: VkBool32,
    pub shaderStorageImageArrayNonUniformIndexing: VkBool32,
    pub shaderInputAttachmentArrayNonUniformIndexing: VkBool32,
    pub shaderUniformTexelBufferArrayNonUniformIndexing: VkBool32,
    pub shaderStorageTexelBufferArrayNonUniformIndexing: VkBool32,
    pub descriptorBindingUniformBufferUpdateAfterBind: VkBool32,
    pub descriptorBindingSampledImageUpdateAfterBind: VkBool32,
    pub descriptorBindingStorageImageUpdateAfterBind: VkBool32,
    pub descriptorBindingStorageBufferUpdateAfterBind: VkBool32,
    pub descriptorBindingUniformTexelBufferUpdateAfterBind: VkBool32,
    pub descriptorBindingStorageTexelBufferUpdateAfterBind: VkBool32,
    pub descriptorBindingUpdateUnusedWhilePending: VkBool32,
    pub descriptorBindingPartiallyBound: VkBool32,
    pub descriptorBindingVariableDescriptorCount: VkBool32,
    pub runtimeDescriptorArray: VkBool32,
    pub samplerFilterMinmax: VkBool32,
    pub scalarBlockLayout: VkBool32,
    pub imagelessFramebuffer: VkBool32,
    pub uniformBufferStandardLayout: VkBool32,
    pub shaderSubgroupExtendedTypes: VkBool32,
    pub separateDepthStencilLayouts: VkBool32,
    pub hostQueryReset: VkBool32,
    pub timelineSemaphore: VkBool32,
    pub bufferDeviceAddress: VkBool32,
    pub bufferDeviceAddressCaptureReplay: VkBool32,
    pub bufferDeviceAddressMultiDevice: VkBool32,
    pub vulkanMemoryModel: VkBool32,
    pub vulkanMemoryModelDeviceScope: VkBool32,
    pub vulkanMemoryModelAvailabilityVisibilityChains: VkBool32,
    pub shaderOutputViewportIndex: VkBool32,
    pub shaderOutputLayer: VkBool32,
    pub subgroupBroadcastDynamicId: VkBool32,
}

impl Default for VkPhysicalDeviceVulkan12Features {
    fn default() -> Self {
        let mut s: Self = unsafe { core::mem::zeroed() };
        s.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES;
        s
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VkPhysicalDeviceVulkan13Features {
    pub sType: u32,
    pub pNext: *mut c_void,
    pub robustImageAccess: VkBool32,
    pub inlineUniformBlock: VkBool32,
    pub descriptorBindingInlineUniformBlockUpdateAfterBind: VkBool32,
    pub pipelineCreationCacheControl: VkBool32,
    pub privateData: VkBool32,
    pub shaderDemoteToHelperInvocation: VkBool32,
    pub shaderTerminateInvocation: VkBool32,
    pub subgroupSizeControl: VkBool32,
    pub computeFullSubgroups: VkBool32,
    pub synchronization2: VkBool32,
    pub textureCompressionASTC_HDR: VkBool32,
    pub shaderZeroInitializeWorkgroupMemory: VkBool32,
    pub dynamicRendering: VkBool32,
    pub shaderIntegerDotProduct: VkBool32,
    pub maintenance4: VkBool32,
}

impl Default for VkPhysicalDeviceVulkan13Features {
    fn default() -> Self {
        let mut s: Self = unsafe { core::mem::zeroed() };
        s.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES;
        s
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VkPhysicalDeviceRobustness2FeaturesEXT {
    pub sType: u32,
    pub pNext: *mut c_void,
    pub robustBufferAccess2: VkBool32,
    pub robustImageAccess2: VkBool32,
    pub nullDescriptor: VkBool32,
}

impl Default for VkPhysicalDeviceRobustness2FeaturesEXT {
    fn default() -> Self {
        Self {
            sType: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ROBUSTNESS_2_FEATURES_EXT,
            pNext: ptr::null_mut(),
            robustBufferAccess2: 0,
            robustImageAccess2: 0,
            nullDescriptor: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VkPhysicalDeviceMaintenance5FeaturesKHR {
    pub sType: u32,
    pub pNext: *mut c_void,
    pub maintenance5: VkBool32,
}

impl Default for VkPhysicalDeviceMaintenance5FeaturesKHR {
    fn default() -> Self {
        Self {
            sType: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MAINTENANCE_5_FEATURES_KHR,
            pNext: ptr::null_mut(),
            maintenance5: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VkPhysicalDeviceMaintenance6FeaturesKHR {
    pub sType: u32,
    pub pNext: *mut c_void,
    pub maintenance6: VkBool32,
}

impl Default for VkPhysicalDeviceMaintenance6FeaturesKHR {
    fn default() -> Self {
        Self {
            sType: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MAINTENANCE_6_FEATURES_KHR,
            pNext: ptr::null_mut(),
            maintenance6: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VkPhysicalDeviceDepthClipEnableFeaturesEXT {
    pub sType: u32,
    pub pNext: *mut c_void,
    pub depthClipEnable: VkBool32,
}

impl Default for VkPhysicalDeviceDepthClipEnableFeaturesEXT {
    fn default() -> Self {
        Self {
            sType: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DEPTH_CLIP_ENABLE_FEATURES_EXT,
            pNext: ptr::null_mut(),
            depthClipEnable: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VkPhysicalDeviceTransformFeedbackFeaturesEXT {
    pub sType: u32,
    pub pNext: *mut c_void,
    pub transformFeedback: VkBool32,
    pub geometryStreams: VkBool32,
}

impl Default for VkPhysicalDeviceTransformFeedbackFeaturesEXT {
    fn default() -> Self {
        Self {
            sType: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_TRANSFORM_FEEDBACK_FEATURES_EXT,
            pNext: ptr::null_mut(),
            transformFeedback: 0,
            geometryStreams: 0,
        }
    }
}

// --- Windows Registry & Security constants ---
pub const HKEY_LOCAL_MACHINE: HKEY = 0x8000_0002usize as HKEY;
pub const KEY_READ: DWORD = 0x0002_0019;
pub const KEY_SET_VALUE: DWORD = 0x0002;
pub const KEY_QUERY_VALUE: DWORD = 0x0001;
pub const KEY_ENUMERATE_SUB_KEYS: DWORD = 0x0008;
pub const REG_SZ: DWORD = 1;
pub const REG_MULTI_SZ: DWORD = 7;
pub const ERROR_SUCCESS: i32 = 0;
pub const ERROR_NO_MORE_ITEMS: i32 = 259;
pub const ERROR_FILE_NOT_FOUND: i32 = 2;
pub const SDDL_REVISION_1: DWORD = 1;
pub const SE_FILE_OBJECT: u32 = 1;
pub const DACL_SECURITY_INFORMATION: DWORD = 0x0000_0004;
pub const PROTECTED_DACL_SECURITY_INFORMATION: DWORD = 0x8000_0000;

// --- Validation / GDI / Debug / ToolHelp / DbgHelp constants & structs ---
pub type HCURSOR = HANDLE;
pub type HICON = HANDLE;
pub const SW_SHOWNORMAL: i32 = 1;
pub const DI_NORMAL: UINT = 0x0003;
pub const IDC_WAIT: usize = 32514;
pub const COLOR_WINDOW: usize = 5;
pub const WAIT_OBJECT_0: DWORD = 0;
pub const WAIT_TIMEOUT: DWORD = 258;
pub const QS_ALLINPUT: DWORD = 0x04FF;
pub const INFINITE: DWORD = 0xFFFF_FFFF;
pub const INVALID_HANDLE_VALUE: HANDLE = (-1isize) as HANDLE;

pub const DEBUG_ONLY_THIS_PROCESS: DWORD = 0x0000_0002;
pub const DBG_CONTINUE: DWORD = 0x0001_0002;
pub const DBG_EXCEPTION_NOT_HANDLED: DWORD = 0x8001_0001;
pub const EXCEPTION_BREAKPOINT: DWORD = 0x8000_0003;
pub const EXCEPTION_DEBUG_EVENT: DWORD = 1;
pub const CREATE_THREAD_DEBUG_EVENT: DWORD = 2;
pub const CREATE_PROCESS_DEBUG_EVENT: DWORD = 3;
pub const EXIT_PROCESS_DEBUG_EVENT: DWORD = 5;
pub const LOAD_DLL_DEBUG_EVENT: DWORD = 6;
pub const OUTPUT_DEBUG_STRING_EVENT: DWORD = 8;

pub const PROCESS_QUERY_INFORMATION: DWORD = 0x0400;
pub const PROCESS_VM_READ: DWORD = 0x0010;
pub const THREAD_SUSPEND_RESUME: DWORD = 0x0002;
pub const THREAD_GET_CONTEXT: DWORD = 0x0008;
pub const THREAD_QUERY_INFORMATION: DWORD = 0x0040;
pub const TH32CS_SNAPTHREAD: DWORD = 0x0000_0004;
pub const CONTEXT_AMD64_FULL: DWORD = 0x0010_000B;
pub const IMAGE_FILE_MACHINE_AMD64: DWORD = 0x8664;
pub const ADDR_MODE_FLAT: u32 = 3;
pub const SYMOPT_DEFERRED_LOADS: DWORD = 0x0000_0004;
pub const SYMOPT_FAIL_CRITICAL_ERRORS: DWORD = 0x0000_0200;
pub const SYMOPT_NO_PROMPTS: DWORD = 0x0008_0000;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DXGI_ADAPTER_DESC {
    pub Description: [WCHAR; 128],
    pub VendorId: UINT,
    pub DeviceId: UINT,
    pub SubSysId: UINT,
    pub Revision: UINT,
    pub DedicatedVideoMemory: usize,
    pub DedicatedSystemMemory: usize,
    pub SharedSystemMemory: usize,
    pub AdapterLuid: LUID,
}

impl Default for DXGI_ADAPTER_DESC {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DXGI_SWAP_CHAIN_DESC1 {
    pub Width: UINT,
    pub Height: UINT,
    pub Format: UINT,
    pub Stereo: BOOL,
    pub SampleDesc: DXGI_SAMPLE_DESC,
    pub BufferUsage: UINT,
    pub BufferCount: UINT,
    pub Scaling: UINT,
    pub SwapEffect: UINT,
    pub AlphaMode: UINT,
    pub Flags: UINT,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ICONINFO {
    pub fIcon: BOOL,
    pub xHotspot: DWORD,
    pub yHotspot: DWORD,
    pub hbmMask: HBITMAP,
    pub hbmColor: HBITMAP,
}

impl Default for ICONINFO {
    fn default() -> Self {
        Self {
            fIcon: 0,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: ptr::null_mut(),
            hbmColor: ptr::null_mut(),
        }
    }
}

#[repr(C)]
pub struct STARTUPINFOW {
    pub cb: DWORD,
    pub lpReserved: *mut WCHAR,
    pub lpDesktop: *mut WCHAR,
    pub lpTitle: *mut WCHAR,
    pub dwX: DWORD,
    pub dwY: DWORD,
    pub dwXSize: DWORD,
    pub dwYSize: DWORD,
    pub dwXCountChars: DWORD,
    pub dwYCountChars: DWORD,
    pub dwFillAttribute: DWORD,
    pub dwFlags: DWORD,
    pub wShowWindow: WORD,
    pub cbReserved2: WORD,
    pub lpReserved2: *mut BYTE,
    pub hStdInput: HANDLE,
    pub hStdOutput: HANDLE,
    pub hStdError: HANDLE,
}

impl Default for STARTUPINFOW {
    fn default() -> Self {
        let mut s: Self = unsafe { core::mem::zeroed() };
        s.cb = core::mem::size_of::<Self>() as DWORD;
        s
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PROCESS_INFORMATION {
    pub hProcess: HANDLE,
    pub hThread: HANDLE,
    pub dwProcessId: DWORD,
    pub dwThreadId: DWORD,
}

impl Default for PROCESS_INFORMATION {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OUTPUT_DEBUG_STRING_INFO {
    pub lpDebugStringData: *mut c_void,
    pub fUnicode: WORD,
    pub nDebugStringLength: WORD,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CREATE_PROCESS_DEBUG_INFO_HEAD {
    pub hFile: HANDLE,
    pub hProcess: HANDLE,
    pub hThread: HANDLE,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CREATE_THREAD_DEBUG_INFO_HEAD {
    pub hThread: HANDLE,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LOAD_DLL_DEBUG_INFO_HEAD {
    pub hFile: HANDLE,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DEBUG_EVENT {
    pub dwDebugEventCode: DWORD,
    pub dwProcessId: DWORD,
    pub dwThreadId: DWORD,
    pub _pad: DWORD,
    pub payload: [u8; 160],
}

impl Default for DEBUG_EVENT {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct THREADENTRY32 {
    pub dwSize: DWORD,
    pub cntUsage: DWORD,
    pub th32ThreadID: DWORD,
    pub th32OwnerProcessID: DWORD,
    pub tpBasePri: LONG,
    pub tpDeltaPri: LONG,
    pub dwFlags: DWORD,
}

/// AMD64 Windows `CONTEXT` (1232 bytes, 16-byte aligned; exact offsets verified via mingw-gcc).
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct AMD64_CONTEXT {
    pub _head: [u8; 48],
    pub ContextFlags: DWORD,
    pub _mid1: [u8; 100],
    pub Rsp: u64,
    pub Rbp: u64,
    pub _mid2: [u8; 16],
    pub R8: u64,
    pub _mid3: [u8; 56],
    pub Rip: u64,
    pub _tail: [u8; 1232 - 256],
}

impl Default for AMD64_CONTEXT {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ADDRESS64 {
    pub Offset: u64,
    pub Segment: WORD,
    pub _pad: WORD,
    pub Mode: u32,
}

/// Win64 `STACKFRAME64` (264 bytes; `AddrPC` @ 0, `AddrFrame` @ 32, `AddrStack` @ 48).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct STACKFRAME64 {
    pub AddrPC: ADDRESS64,
    pub AddrReturn: ADDRESS64,
    pub AddrFrame: ADDRESS64,
    pub AddrStack: ADDRESS64,
    pub _rest: [u8; 264 - 64],
}

impl Default for STACKFRAME64 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}

/// Win64 `IMAGEHLP_MODULE64` (1680 bytes; `BaseOfImage` @ 8, `ModuleName` @ 36).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct IMAGEHLP_MODULE64 {
    pub SizeOfStruct: DWORD,
    pub _pad0: DWORD,
    pub BaseOfImage: u64,
    pub ImageSize: DWORD,
    pub TimeDateStamp: DWORD,
    pub CheckSum: DWORD,
    pub NumSyms: DWORD,
    pub SymType: DWORD,
    pub ModuleName: [c_char; 32],
    pub _rest: [u8; 1680 - 68],
}

impl Default for IMAGEHLP_MODULE64 {
    fn default() -> Self {
        let mut m: Self = unsafe { core::mem::zeroed() };
        m.SizeOfStruct = core::mem::size_of::<Self>() as DWORD;
        m
    }
}

/// Encode a Rust `&str` as a NUL-terminated UTF-16 vector for Windows `*W` APIs.
pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Decode a NUL-terminated UTF-16 slice into a Rust `String`.
pub fn from_wide_nul(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// Windows API imports on `cfg(windows)`, with matching no-op stubs on `cfg(not(windows))`
/// so every acceptance fixture and installer binary compiles and typechecks cleanly on Linux.
#[cfg(windows)]
pub mod sys {
    use super::*;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn GetModuleHandleW(name: *const WCHAR) -> HMODULE;
        pub fn GetModuleFileNameW(module: HMODULE, buf: *mut WCHAR, size: DWORD) -> DWORD;
        pub fn LoadLibraryW(name: *const WCHAR) -> HMODULE;
        pub fn LoadLibraryExW(name: *const WCHAR, file: HANDLE, flags: DWORD) -> HMODULE;
        pub fn FreeLibrary(module: HMODULE) -> BOOL;
        pub fn GetProcAddress(module: HMODULE, name: *const c_char) -> FARPROC;
        pub fn GetLastError() -> DWORD;
        pub fn GetTickCount64() -> u64;
        pub fn Sleep(ms: DWORD);
        pub fn SwitchToThread() -> BOOL;
        pub fn QueryPerformanceFrequency(freq: *mut LARGE_INTEGER) -> BOOL;
        pub fn QueryPerformanceCounter(count: *mut LARGE_INTEGER) -> BOOL;
        pub fn SetDllDirectoryW(path: *const WCHAR) -> BOOL;
        pub fn LocalFree(mem: *mut c_void) -> *mut c_void;
        pub fn CloseHandle(handle: HANDLE) -> BOOL;
        pub fn GetCurrentProcessId() -> DWORD;
        pub fn CreateProcessW(
            app: *const WCHAR,
            cmd: *mut WCHAR,
            proc_attr: *mut c_void,
            thread_attr: *mut c_void,
            inherit: BOOL,
            flags: DWORD,
            env: *mut c_void,
            cwd: *const WCHAR,
            startup: *mut STARTUPINFOW,
            info: *mut PROCESS_INFORMATION,
        ) -> BOOL;
        pub fn WaitForDebugEvent(event: *mut DEBUG_EVENT, timeout_ms: DWORD) -> BOOL;
        pub fn ContinueDebugEvent(pid: DWORD, tid: DWORD, status: DWORD) -> BOOL;
        pub fn ReadProcessMemory(
            process: HANDLE,
            base: *const c_void,
            buf: *mut c_void,
            size: usize,
            read: *mut usize,
        ) -> BOOL;
        pub fn OpenProcess(access: DWORD, inherit: BOOL, pid: DWORD) -> HANDLE;
        pub fn CreateToolhelp32Snapshot(flags: DWORD, pid: DWORD) -> HANDLE;
        pub fn Thread32First(snapshot: HANDLE, entry: *mut THREADENTRY32) -> BOOL;
        pub fn Thread32Next(snapshot: HANDLE, entry: *mut THREADENTRY32) -> BOOL;
        pub fn OpenThread(access: DWORD, inherit: BOOL, tid: DWORD) -> HANDLE;
        pub fn SuspendThread(thread: HANDLE) -> DWORD;
        pub fn ResumeThread(thread: HANDLE) -> DWORD;
        pub fn GetThreadContext(thread: HANDLE, ctx: *mut AMD64_CONTEXT) -> BOOL;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        pub fn DefWindowProcW(hwnd: HWND, msg: UINT, wp: usize, lp: isize) -> isize;
        pub fn RegisterClassW(wc: *const WNDCLASSW) -> WORD;
        pub fn UnregisterClassW(name: *const WCHAR, inst: HMODULE) -> BOOL;
        pub fn CreateWindowExW(
            ex_style: DWORD,
            class_name: *const WCHAR,
            title: *const WCHAR,
            style: DWORD,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: HWND,
            menu: HANDLE,
            instance: HMODULE,
            param: *mut c_void,
        ) -> HWND;
        pub fn DestroyWindow(hwnd: HWND) -> BOOL;
        pub fn IsWindow(hwnd: HWND) -> BOOL;
        pub fn ShowWindow(hwnd: HWND, cmd: i32) -> BOOL;
        pub fn UpdateWindow(hwnd: HWND) -> BOOL;
        pub fn AdjustWindowRect(rect: *mut RECT, style: DWORD, menu: BOOL) -> BOOL;
        pub fn PeekMessageW(
            msg: *mut MSG,
            hwnd: HWND,
            min: UINT,
            max: UINT,
            remove: UINT,
        ) -> BOOL;
        pub fn TranslateMessage(msg: *const MSG) -> BOOL;
        pub fn DispatchMessageW(msg: *const MSG) -> isize;
        pub fn MsgWaitForMultipleObjects(
            count: DWORD,
            handles: *const HANDLE,
            wait_all: BOOL,
            timeout_ms: DWORD,
            wake_mask: DWORD,
        ) -> DWORD;
        pub fn BeginPaint(hwnd: HWND, ps: *mut PAINTSTRUCT) -> HDC;
        pub fn EndPaint(hwnd: HWND, ps: *const PAINTSTRUCT) -> BOOL;
        pub fn ClientToScreen(hwnd: HWND, pt: *mut POINT) -> BOOL;
        pub fn GetDC(hwnd: HWND) -> HDC;
        pub fn ReleaseDC(hwnd: HWND, hdc: HDC) -> i32;
        pub fn SetProcessDPIAware() -> BOOL;
        pub fn MessageBoxW(hwnd: HWND, text: *const WCHAR, title: *const WCHAR, flags: UINT)
            -> i32;
        pub fn CreateIconIndirect(info: *mut ICONINFO) -> HICON;
        pub fn DrawIconEx(
            hdc: HDC,
            x: i32,
            y: i32,
            icon: HICON,
            w: i32,
            h: i32,
            step: UINT,
            brush: HANDLE,
            flags: UINT,
        ) -> BOOL;
        pub fn LoadCursorW(inst: HMODULE, name: *const WCHAR) -> HCURSOR;
        pub fn SetCursor(cursor: HCURSOR) -> HCURSOR;
        pub fn DestroyCursor(cursor: HCURSOR) -> BOOL;
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        pub fn CreateCompatibleDC(hdc: HDC) -> HDC;
        pub fn DeleteDC(hdc: HDC) -> BOOL;
        pub fn CreateBitmap(w: i32, h: i32, planes: UINT, bpp: UINT, bits: *const c_void) -> HBITMAP;
        pub fn CreateDIBSection(
            hdc: HDC,
            bmi: *const BITMAPINFO,
            usage: UINT,
            bits: *mut *mut c_void,
            section: HANDLE,
            offset: DWORD,
        ) -> HBITMAP;
        pub fn SelectObject(hdc: HDC, obj: HGDIOBJ) -> HGDIOBJ;
        pub fn DeleteObject(obj: HGDIOBJ) -> BOOL;
        pub fn BitBlt(
            dst: HDC,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            src: HDC,
            sx: i32,
            sy: i32,
            rop: DWORD,
        ) -> BOOL;
        pub fn GdiFlush() -> BOOL;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        pub fn RegOpenKeyExW(
            hkey: HKEY,
            subkey: *const WCHAR,
            options: DWORD,
            sam: DWORD,
            out: *mut HKEY,
        ) -> i32;
        pub fn RegCloseKey(hkey: HKEY) -> i32;
        pub fn RegEnumKeyExW(
            hkey: HKEY,
            index: DWORD,
            name: *mut WCHAR,
            name_len: *mut DWORD,
            reserved: *mut DWORD,
            class: *mut WCHAR,
            class_len: *mut DWORD,
            last_write: *mut c_void,
        ) -> i32;
        pub fn RegQueryValueExW(
            hkey: HKEY,
            name: *const WCHAR,
            reserved: *mut DWORD,
            val_type: *mut DWORD,
            data: *mut BYTE,
            data_len: *mut DWORD,
        ) -> i32;
        pub fn RegSetValueExW(
            hkey: HKEY,
            name: *const WCHAR,
            reserved: DWORD,
            val_type: DWORD,
            data: *const BYTE,
            data_len: DWORD,
        ) -> i32;
        pub fn RegDeleteValueW(hkey: HKEY, name: *const WCHAR) -> i32;
        pub fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl: *const WCHAR,
            rev: DWORD,
            out_sd: *mut *mut c_void,
            out_len: *mut DWORD,
        ) -> BOOL;
        pub fn GetSecurityDescriptorDacl(
            sd: *mut c_void,
            present: *mut BOOL,
            dacl: *mut *mut c_void,
            defaulted: *mut BOOL,
        ) -> BOOL;
        pub fn SetNamedSecurityInfoW(
            name: *mut WCHAR,
            obj_type: u32,
            sec_info: DWORD,
            owner: *mut c_void,
            group: *mut c_void,
            dacl: *mut c_void,
            sacl: *mut c_void,
        ) -> DWORD;
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        pub fn IsUserAnAdmin() -> BOOL;
    }
}

#[cfg(not(windows))]
pub mod sys {
    use super::*;

    pub unsafe fn GetModuleHandleW(_name: *const WCHAR) -> HMODULE {
        ptr::null_mut()
    }
    pub unsafe fn GetModuleFileNameW(_module: HMODULE, _buf: *mut WCHAR, _size: DWORD) -> DWORD {
        0
    }
    pub unsafe fn LoadLibraryW(_name: *const WCHAR) -> HMODULE {
        ptr::null_mut()
    }
    pub unsafe fn LoadLibraryExW(_name: *const WCHAR, _file: HANDLE, _flags: DWORD) -> HMODULE {
        ptr::null_mut()
    }
    pub unsafe fn FreeLibrary(_module: HMODULE) -> BOOL {
        0
    }
    pub unsafe fn GetProcAddress(_module: HMODULE, _name: *const c_char) -> FARPROC {
        ptr::null()
    }
    pub unsafe fn GetLastError() -> DWORD {
        0
    }
    pub unsafe fn GetTickCount64() -> u64 {
        0
    }
    pub unsafe fn Sleep(_ms: DWORD) {}
    pub unsafe fn SwitchToThread() -> BOOL {
        0
    }
    pub unsafe fn QueryPerformanceFrequency(freq: *mut LARGE_INTEGER) -> BOOL {
        if !freq.is_null() {
            (*freq).quad_part = 1_000_000;
        }
        1
    }
    pub unsafe fn QueryPerformanceCounter(count: *mut LARGE_INTEGER) -> BOOL {
        if !count.is_null() {
            (*count).quad_part = 0;
        }
        1
    }
    pub unsafe fn SetDllDirectoryW(_path: *const WCHAR) -> BOOL {
        0
    }
    pub unsafe fn LocalFree(_mem: *mut c_void) -> *mut c_void {
        ptr::null_mut()
    }
    pub unsafe extern "system" fn DefWindowProcW(
        _hwnd: HWND,
        _msg: UINT,
        _wp: usize,
        _lp: isize,
    ) -> isize {
        0
    }
    pub unsafe fn RegisterClassW(_wc: *const WNDCLASSW) -> WORD {
        0
    }
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn CreateWindowExW(
        _ex_style: DWORD,
        _class_name: *const WCHAR,
        _title: *const WCHAR,
        _style: DWORD,
        _x: i32,
        _y: i32,
        _w: i32,
        _h: i32,
        _parent: HWND,
        _menu: HANDLE,
        _instance: HMODULE,
        _param: *mut c_void,
    ) -> HWND {
        ptr::null_mut()
    }
    pub unsafe fn DestroyWindow(_hwnd: HWND) -> BOOL {
        0
    }
    pub unsafe fn ShowWindow(_hwnd: HWND, _cmd: i32) -> BOOL {
        0
    }
    pub unsafe fn UpdateWindow(_hwnd: HWND) -> BOOL {
        0
    }
    pub unsafe fn AdjustWindowRect(_rect: *mut RECT, _style: DWORD, _menu: BOOL) -> BOOL {
        0
    }
    pub unsafe fn PeekMessageW(
        _msg: *mut MSG,
        _hwnd: HWND,
        _min: UINT,
        _max: UINT,
        _remove: UINT,
    ) -> BOOL {
        0
    }
    pub unsafe fn TranslateMessage(_msg: *const MSG) -> BOOL {
        0
    }
    pub unsafe fn DispatchMessageW(_msg: *const MSG) -> isize {
        0
    }
    pub unsafe fn BeginPaint(_hwnd: HWND, _ps: *mut PAINTSTRUCT) -> HDC {
        ptr::null_mut()
    }
    pub unsafe fn EndPaint(_hwnd: HWND, _ps: *const PAINTSTRUCT) -> BOOL {
        0
    }
    pub unsafe fn ClientToScreen(_hwnd: HWND, _pt: *mut POINT) -> BOOL {
        0
    }
    pub unsafe fn GetDC(_hwnd: HWND) -> HDC {
        ptr::null_mut()
    }
    pub unsafe fn ReleaseDC(_hwnd: HWND, _hdc: HDC) -> i32 {
        0
    }
    pub unsafe fn SetProcessDPIAware() -> BOOL {
        0
    }
    pub unsafe fn MessageBoxW(
        _hwnd: HWND,
        _text: *const WCHAR,
        _title: *const WCHAR,
        _flags: UINT,
    ) -> i32 {
        0
    }
    pub unsafe fn CreateCompatibleDC(_hdc: HDC) -> HDC {
        ptr::null_mut()
    }
    pub unsafe fn DeleteDC(_hdc: HDC) -> BOOL {
        0
    }
    pub unsafe fn CreateDIBSection(
        _hdc: HDC,
        _bmi: *const BITMAPINFO,
        _usage: UINT,
        _bits: *mut *mut c_void,
        _section: HANDLE,
        _offset: DWORD,
    ) -> HBITMAP {
        ptr::null_mut()
    }
    pub unsafe fn SelectObject(_hdc: HDC, _obj: HGDIOBJ) -> HGDIOBJ {
        ptr::null_mut()
    }
    pub unsafe fn DeleteObject(_obj: HGDIOBJ) -> BOOL {
        0
    }
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn BitBlt(
        _dst: HDC,
        _x: i32,
        _y: i32,
        _w: i32,
        _h: i32,
        _src: HDC,
        _sx: i32,
        _sy: i32,
        _rop: DWORD,
    ) -> BOOL {
        0
    }
    pub unsafe fn GdiFlush() -> BOOL {
        0
    }
    pub unsafe fn RegOpenKeyExW(
        _hkey: HKEY,
        _subkey: *const WCHAR,
        _options: DWORD,
        _sam: DWORD,
        _out: *mut HKEY,
    ) -> i32 {
        ERROR_FILE_NOT_FOUND
    }
    pub unsafe fn RegCloseKey(_hkey: HKEY) -> i32 {
        ERROR_SUCCESS
    }
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn RegEnumKeyExW(
        _hkey: HKEY,
        _index: DWORD,
        _name: *mut WCHAR,
        _name_len: *mut DWORD,
        _reserved: *mut DWORD,
        _class: *mut WCHAR,
        _class_len: *mut DWORD,
        _last_write: *mut c_void,
    ) -> i32 {
        ERROR_NO_MORE_ITEMS
    }
    pub unsafe fn RegQueryValueExW(
        _hkey: HKEY,
        _name: *const WCHAR,
        _reserved: *mut DWORD,
        _val_type: *mut DWORD,
        _data: *mut BYTE,
        _data_len: *mut DWORD,
    ) -> i32 {
        ERROR_FILE_NOT_FOUND
    }
    pub unsafe fn RegSetValueExW(
        _hkey: HKEY,
        _name: *const WCHAR,
        _reserved: DWORD,
        _val_type: DWORD,
        _data: *const BYTE,
        _data_len: DWORD,
    ) -> i32 {
        ERROR_FILE_NOT_FOUND
    }
    pub unsafe fn RegDeleteValueW(_hkey: HKEY, _name: *const WCHAR) -> i32 {
        ERROR_FILE_NOT_FOUND
    }
    pub unsafe fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        _sddl: *const WCHAR,
        _rev: DWORD,
        _out_sd: *mut *mut c_void,
        _out_len: *mut DWORD,
    ) -> BOOL {
        0
    }
    pub unsafe fn GetSecurityDescriptorDacl(
        _sd: *mut c_void,
        _present: *mut BOOL,
        _dacl: *mut *mut c_void,
        _defaulted: *mut BOOL,
    ) -> BOOL {
        0
    }
    pub unsafe fn SetNamedSecurityInfoW(
        _name: *mut WCHAR,
        _obj_type: u32,
        _sec_info: DWORD,
        _owner: *mut c_void,
        _group: *mut c_void,
        _dacl: *mut c_void,
        _sacl: *mut c_void,
    ) -> DWORD {
        ERROR_FILE_NOT_FOUND as DWORD
    }
    pub unsafe fn IsUserAnAdmin() -> BOOL {
        0
    }
    pub unsafe fn CloseHandle(_handle: HANDLE) -> BOOL {
        0
    }
    pub unsafe fn GetCurrentProcessId() -> DWORD {
        0
    }
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn CreateProcessW(
        _app: *const WCHAR,
        _cmd: *mut WCHAR,
        _proc_attr: *mut c_void,
        _thread_attr: *mut c_void,
        _inherit: BOOL,
        _flags: DWORD,
        _env: *mut c_void,
        _cwd: *const WCHAR,
        _startup: *mut STARTUPINFOW,
        _info: *mut PROCESS_INFORMATION,
    ) -> BOOL {
        0
    }
    pub unsafe fn WaitForDebugEvent(_event: *mut DEBUG_EVENT, _timeout_ms: DWORD) -> BOOL {
        0
    }
    pub unsafe fn ContinueDebugEvent(_pid: DWORD, _tid: DWORD, _status: DWORD) -> BOOL {
        0
    }
    pub unsafe fn ReadProcessMemory(
        _process: HANDLE,
        _base: *const c_void,
        _buf: *mut c_void,
        _size: usize,
        _read: *mut usize,
    ) -> BOOL {
        0
    }
    pub unsafe fn OpenProcess(_access: DWORD, _inherit: BOOL, _pid: DWORD) -> HANDLE {
        ptr::null_mut()
    }
    pub unsafe fn CreateToolhelp32Snapshot(_flags: DWORD, _pid: DWORD) -> HANDLE {
        INVALID_HANDLE_VALUE
    }
    pub unsafe fn Thread32First(_snapshot: HANDLE, _entry: *mut THREADENTRY32) -> BOOL {
        0
    }
    pub unsafe fn Thread32Next(_snapshot: HANDLE, _entry: *mut THREADENTRY32) -> BOOL {
        0
    }
    pub unsafe fn OpenThread(_access: DWORD, _inherit: BOOL, _tid: DWORD) -> HANDLE {
        ptr::null_mut()
    }
    pub unsafe fn SuspendThread(_thread: HANDLE) -> DWORD {
        u32::MAX
    }
    pub unsafe fn ResumeThread(_thread: HANDLE) -> DWORD {
        0
    }
    pub unsafe fn GetThreadContext(_thread: HANDLE, _ctx: *mut AMD64_CONTEXT) -> BOOL {
        0
    }
    pub unsafe fn UnregisterClassW(_name: *const WCHAR, _inst: HMODULE) -> BOOL {
        0
    }
    pub unsafe fn IsWindow(_hwnd: HWND) -> BOOL {
        0
    }
    pub unsafe fn MsgWaitForMultipleObjects(
        _count: DWORD,
        _handles: *const HANDLE,
        _wait_all: BOOL,
        _timeout_ms: DWORD,
        _wake_mask: DWORD,
    ) -> DWORD {
        WAIT_TIMEOUT
    }
    pub unsafe fn CreateIconIndirect(_info: *mut ICONINFO) -> HICON {
        ptr::null_mut()
    }
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn DrawIconEx(
        _hdc: HDC,
        _x: i32,
        _y: i32,
        _icon: HICON,
        _w: i32,
        _h: i32,
        _step: UINT,
        _brush: HANDLE,
        _flags: UINT,
    ) -> BOOL {
        0
    }
    pub unsafe fn LoadCursorW(_inst: HMODULE, _name: *const WCHAR) -> HCURSOR {
        ptr::null_mut()
    }
    pub unsafe fn SetCursor(_cursor: HCURSOR) -> HCURSOR {
        ptr::null_mut()
    }
    pub unsafe fn DestroyCursor(_cursor: HCURSOR) -> BOOL {
        0
    }
    pub unsafe fn CreateBitmap(
        _w: i32,
        _h: i32,
        _planes: UINT,
        _bpp: UINT,
        _bits: *const c_void,
    ) -> HBITMAP {
        ptr::null_mut()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::size_of;

    #[test]
    fn abi_struct_sizes_match_windows_and_vulkan_headers() {
        assert_eq!(size_of::<GUID>(), 16);
        assert_eq!(size_of::<LUID>(), 8);
        assert_eq!(size_of::<POINT>(), 8);
        assert_eq!(size_of::<RECT>(), 16);
        assert_eq!(size_of::<D3DKMT_OPENADAPTERFROMLUID>(), 12);
        assert_eq!(size_of::<D3DKMT_CLOSEADAPTER>(), 4);
        assert_eq!(size_of::<VkPhysicalDeviceLimits>(), 504);
        assert_eq!(core::mem::align_of::<VkPhysicalDeviceLimits>(), 8);
        assert_eq!(core::mem::offset_of!(VkPhysicalDeviceProperties, limits), 296);
        assert_eq!(size_of::<VkPhysicalDeviceFeatures>(), 55 * 4);
        assert_eq!(size_of::<VkPhysicalDeviceProperties>(), 824);
        assert_eq!(size_of::<VkPhysicalDeviceProperties2>(), 840);
        assert_eq!(size_of::<D3D11_TEXTURE2D_DESC>(), 44);
        assert_eq!(size_of::<D3D11_BUFFER_DESC>(), 24);
        assert_eq!(size_of::<D3D11_VIEWPORT>(), 24);
        assert_eq!(size_of::<D3D11_RASTERIZER_DESC>(), 40);
        assert_eq!(size_of::<D3D11_SAMPLER_DESC>(), 52);
        assert_eq!(size_of::<D2D1_COLOR_F>(), 16);
        assert_eq!(size_of::<D2D1_MATRIX_3X2_F>(), 24);
        assert_eq!(size_of::<DCOMPOSITION_FRAME_STATISTICS>(), 40);
        assert_eq!(size_of::<DXGI_ADAPTER_DESC>(), 304);
        assert_eq!(size_of::<DXGI_SWAP_CHAIN_DESC1>(), 48);
        assert_eq!(size_of::<ICONINFO>(), 32);
        assert_eq!(size_of::<STARTUPINFOW>(), 104);
        assert_eq!(size_of::<PROCESS_INFORMATION>(), 24);
        assert_eq!(size_of::<DEBUG_EVENT>(), 176);
        assert_eq!(core::mem::offset_of!(DEBUG_EVENT, payload), 16);
        assert_eq!(size_of::<OUTPUT_DEBUG_STRING_INFO>(), 16);
        assert_eq!(size_of::<THREADENTRY32>(), 28);
        assert_eq!(size_of::<AMD64_CONTEXT>(), 1232);
        assert_eq!(core::mem::offset_of!(AMD64_CONTEXT, ContextFlags), 48);
        assert_eq!(core::mem::offset_of!(AMD64_CONTEXT, Rsp), 152);
        assert_eq!(core::mem::offset_of!(AMD64_CONTEXT, Rbp), 160);
        assert_eq!(core::mem::offset_of!(AMD64_CONTEXT, R8), 184);
        assert_eq!(core::mem::offset_of!(AMD64_CONTEXT, Rip), 248);
        assert_eq!(size_of::<STACKFRAME64>(), 264);
        assert_eq!(core::mem::offset_of!(STACKFRAME64, AddrFrame), 32);
        assert_eq!(core::mem::offset_of!(STACKFRAME64, AddrStack), 48);
        assert_eq!(size_of::<IMAGEHLP_MODULE64>(), 1680);
        assert_eq!(core::mem::offset_of!(IMAGEHLP_MODULE64, BaseOfImage), 8);
        assert_eq!(core::mem::offset_of!(IMAGEHLP_MODULE64, ModuleName), 36);
    }

    #[test]
    fn wide_roundtrip_preserves_utf16() {
        let w = to_wide("QemuLightningD3D10.dll");
        assert_eq!(w.last(), Some(&0));
        assert_eq!(from_wide_nul(&w), "QemuLightningD3D10.dll");
    }
}
