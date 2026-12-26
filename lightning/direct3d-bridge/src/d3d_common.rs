//! Module: lightning.direct3d_bridge.d3d_common
//! Purpose: Unified DXGI/D3D11/D2D/DComp/D3DCompiler/D3D8 COM call wrappers, adapter
//! selection (`0x1234:0x11F1` / LUID / `--warp`), window creation, and embedded DXBC shaders.
//! Created: 2026-12-25
//! Architecture: Eliminates 8x duplicated DXGI adapter enumeration, D3D11 device setup,
//! COM vtable plumbing, and window creation across all smoke and acceptance binaries.
#![allow(clippy::too_many_arguments)]

use core::ffi::{c_char, c_void};
use core::ptr;
use std::ffi::CString;

use lightning_contracts::memory::{DEVICE_ID as LIGHTNING_DEVICE_ID, VENDOR_ID as LIGHTNING_VENDOR_ID};

use crate::win_ffi::*;

/// Dynamically load a Windows DLL by name and resolve an exported symbol.
///
/// # Safety
/// Caller must ensure `F` matches the exact exported C/stdcall signature.
pub unsafe fn load_proc<F: Copy>(dll_name: &str, symbol: &str) -> Result<(HMODULE, F), HRESULT> {
    let wname = to_wide(dll_name);
    let module = sys::LoadLibraryW(wname.as_ptr());
    if module.is_null() {
        return Err(hresult_from_win32(sys::GetLastError()));
    }
    let cname = CString::new(symbol).map_err(|_| E_INVALIDARG)?;
    let proc = sys::GetProcAddress(module, cname.as_ptr());
    if proc.is_null() {
        let err = hresult_from_win32(sys::GetLastError());
        sys::FreeLibrary(module);
        return Err(if failed(err) { err } else { E_FAIL });
    }
    Ok((module, core::mem::transmute_copy(&proc)))
}

/// Resolve an exported symbol from an already-loaded DLL handle.
///
/// # Safety
/// Caller must ensure `module` is valid and `F` matches the exact symbol signature.
pub unsafe fn get_proc<F: Copy>(module: HMODULE, symbol: &str) -> Option<F> {
    let cname = CString::new(symbol).ok()?;
    let proc = sys::GetProcAddress(module, cname.as_ptr());
    if proc.is_null() {
        None
    } else {
        Some(core::mem::transmute_copy(&proc))
    }
}

pub type PfnCreateDxgiFactory1 =
    unsafe extern "system" fn(*const GUID, *mut *mut c_void) -> HRESULT;
pub type PfnD3d11CreateDevice = unsafe extern "system" fn(
    *mut IDXGIAdapter1,
    UINT,
    HMODULE,
    UINT,
    *const UINT,
    UINT,
    UINT,
    *mut *mut ID3D11Device,
    *mut UINT,
    *mut *mut ID3D11DeviceContext,
) -> HRESULT;
pub type PfnDCompositionCreateDevice =
    unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
pub type PfnD2d1CreateFactory = unsafe extern "system" fn(
    UINT,
    *const GUID,
    *const D2D1_FACTORY_OPTIONS,
    *mut *mut c_void,
) -> HRESULT;
pub type PfnDwmFlush = unsafe extern "system" fn() -> HRESULT;
pub type PfnD3dCompile = unsafe extern "system" fn(
    *const c_void,
    usize,
    *const c_char,
    *const c_void,
    *mut c_void,
    *const c_char,
    *const c_char,
    UINT,
    UINT,
    *mut *mut ID3DBlob,
    *mut *mut ID3DBlob,
) -> HRESULT;
pub type PfnD3dDisassemble = unsafe extern "system" fn(
    *const c_void,
    usize,
    UINT,
    *const c_char,
    *mut *mut ID3DBlob,
) -> HRESULT;
pub type PfnDirect3DCreate8 = unsafe extern "system" fn(UINT) -> *mut IDirect3D8;

/// Create `IDXGIFactory1` from system `dxgi.dll`.
pub fn create_dxgi_factory1() -> Result<ComPtr<IDXGIFactory1>, HRESULT> {
    unsafe {
        let (_m, func): (HMODULE, PfnCreateDxgiFactory1) =
            load_proc("dxgi.dll", "CreateDXGIFactory1")?;
        let mut out: *mut c_void = ptr::null_mut();
        let hr = func(&IID_IDXGI_FACTORY1, &mut out);
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out as *mut IDXGIFactory1))
        } else {
            Err(if failed(hr) { hr } else { E_FAIL })
        }
    }
}

/// Create `ID3D11Device` + immediate `ID3D11DeviceContext` from system `d3d11.dll`.
pub fn d3d11_create_device(
    adapter: Option<&ComPtr<IDXGIAdapter1>>,
    driver_type: UINT,
    flags: UINT,
    levels: &[UINT],
) -> Result<(ComPtr<ID3D11Device>, UINT, ComPtr<ID3D11DeviceContext>), HRESULT> {
    unsafe {
        let (_m, func): (HMODULE, PfnD3d11CreateDevice) =
            load_proc("d3d11.dll", "D3D11CreateDevice")?;
        let mut dev = ptr::null_mut();
        let mut ctx = ptr::null_mut();
        let mut achieved = 0u32;
        let hr = func(
            adapter.map_or(ptr::null_mut(), ComPtr::as_ptr),
            driver_type,
            ptr::null_mut(),
            flags,
            levels.as_ptr(),
            levels.len() as UINT,
            D3D11_SDK_VERSION,
            &mut dev,
            &mut achieved,
            &mut ctx,
        );
        if succeeded(hr) && !dev.is_null() && !ctx.is_null() {
            Ok((ComPtr::from_raw(dev), achieved, ComPtr::from_raw(ctx)))
        } else {
            Err(if failed(hr) { hr } else { E_FAIL })
        }
    }
}

pub fn dcomp_create_device(dxgi_dev: *mut c_void) -> Result<ComPtr<IDCompositionDevice>, HRESULT> {
    unsafe {
        let (_m, func): (HMODULE, PfnDCompositionCreateDevice) =
            load_proc("dcomp.dll", "DCompositionCreateDevice")?;
        let mut out = ptr::null_mut();
        let hr = func(dxgi_dev, &IID_IDCOMPOSITION_DEVICE, &mut out);
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out as *mut IDCompositionDevice))
        } else {
            Err(if failed(hr) { hr } else { E_FAIL })
        }
    }
}

pub fn dcomp_create_device2<T>(
    rendering_dev: *mut c_void,
    iid: &GUID,
) -> Result<ComPtr<T>, HRESULT> {
    unsafe {
        let (_m, func): (HMODULE, PfnDCompositionCreateDevice) =
            load_proc("dcomp.dll", "DCompositionCreateDevice2")?;
        let mut out = ptr::null_mut();
        let hr = func(rendering_dev, iid, &mut out);
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out as *mut T))
        } else {
            Err(if failed(hr) { hr } else { E_FAIL })
        }
    }
}

pub fn d2d1_create_factory1() -> Result<ComPtr<ID2D1Factory1>, HRESULT> {
    unsafe {
        let (_m, func): (HMODULE, PfnD2d1CreateFactory) =
            load_proc("d2d1.dll", "D2D1CreateFactory")?;
        let options = D2D1_FACTORY_OPTIONS::default();
        let mut out = ptr::null_mut();
        let hr = func(
            D2D1_FACTORY_TYPE_SINGLE_THREADED,
            &IID_ID2D1_FACTORY1,
            &options,
            &mut out,
        );
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out as *mut ID2D1Factory1))
        } else {
            Err(if failed(hr) { hr } else { E_FAIL })
        }
    }
}

pub fn dwm_flush() -> HRESULT {
    unsafe {
        match load_proc::<PfnDwmFlush>("dwmapi.dll", "DwmFlush") {
            Ok((_m, f)) => f(),
            Err(hr) => hr,
        }
    }
}

pub fn d3d_compile(
    source: &str,
    entry: &str,
    profile: &str,
    flags: UINT,
) -> Result<ComPtr<ID3DBlob>, (HRESULT, Option<String>)> {
    unsafe {
        let (_m, func): (HMODULE, PfnD3dCompile) =
            load_proc("d3dcompiler_47.dll", "D3DCompile").map_err(|hr| (hr, None))?;
        let entry_c = CString::new(entry).map_err(|_| (E_INVALIDARG, None))?;
        let profile_c = CString::new(profile).map_err(|_| (E_INVALIDARG, None))?;
        let mut code = ptr::null_mut();
        let mut errs = ptr::null_mut();
        let hr = func(
            source.as_ptr() as *const c_void,
            source.len(),
            ptr::null(),
            ptr::null(),
            ptr::null_mut(),
            entry_c.as_ptr(),
            profile_c.as_ptr(),
            flags,
            0,
            &mut code,
            &mut errs,
        );
        let err_text = if !errs.is_null() {
            let blob = ComPtr::from_raw(errs);
            Some(String::from_utf8_lossy(blob_bytes(&blob)).into_owned())
        } else {
            None
        };
        if succeeded(hr) && !code.is_null() {
            Ok(ComPtr::from_raw(code))
        } else {
            Err((if failed(hr) { hr } else { E_FAIL }, err_text))
        }
    }
}

pub fn d3d_disassemble(bytecode: &[u8]) -> Result<String, HRESULT> {
    unsafe {
        let (_m, func): (HMODULE, PfnD3dDisassemble) =
            load_proc("d3dcompiler_47.dll", "D3DDisassemble")?;
        let mut asm = ptr::null_mut();
        let hr = func(
            bytecode.as_ptr() as *const c_void,
            bytecode.len(),
            0,
            ptr::null(),
            &mut asm,
        );
        if succeeded(hr) && !asm.is_null() {
            let blob = ComPtr::from_raw(asm);
            Ok(String::from_utf8_lossy(blob_bytes(&blob)).into_owned())
        } else {
            Err(if failed(hr) { hr } else { E_FAIL })
        }
    }
}

pub fn blob_bytes(blob: &ComPtr<ID3DBlob>) -> &[u8] {
    unsafe {
        let ptr_fn: unsafe extern "system" fn(*mut c_void) -> *const c_void =
            com_vtbl_slot(blob.as_ptr() as *mut c_void, 3);
        let len_fn: unsafe extern "system" fn(*mut c_void) -> usize =
            com_vtbl_slot(blob.as_ptr() as *mut c_void, 4);
        let p = ptr_fn(blob.as_ptr() as *mut c_void) as *const u8;
        let len = len_fn(blob.as_ptr() as *mut c_void);
        if p.is_null() || len == 0 {
            &[]
        } else {
            core::slice::from_raw_parts(p, len)
        }
    }
}

// --- DXGI method wrappers ---
pub fn factory_enum_adapters1(
    factory: &ComPtr<IDXGIFactory1>,
    index: UINT,
) -> Result<ComPtr<IDXGIAdapter1>, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, UINT, *mut *mut IDXGIAdapter1) -> HRESULT =
            com_vtbl_slot(factory.as_ptr() as *mut c_void, 12);
        let mut out = ptr::null_mut();
        let hr = f(factory.as_ptr() as *mut c_void, index, &mut out);
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out))
        } else {
            Err(hr)
        }
    }
}

pub fn factory_create_swap_chain(
    factory: &ComPtr<IDXGIFactory1>,
    device: &ComPtr<ID3D11Device>,
    desc: &mut DXGI_SWAP_CHAIN_DESC,
) -> Result<ComPtr<IDXGISwapChain>, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *mut DXGI_SWAP_CHAIN_DESC,
            *mut *mut IDXGISwapChain,
        ) -> HRESULT = com_vtbl_slot(factory.as_ptr() as *mut c_void, 10);
        let mut out = ptr::null_mut();
        let hr = f(
            factory.as_ptr() as *mut c_void,
            device.as_ptr() as *mut c_void,
            desc,
            &mut out,
        );
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out))
        } else {
            Err(hr)
        }
    }
}

pub fn adapter_get_desc1(adapter: &ComPtr<IDXGIAdapter1>) -> Result<DXGI_ADAPTER_DESC1, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut DXGI_ADAPTER_DESC1) -> HRESULT =
            com_vtbl_slot(adapter.as_ptr() as *mut c_void, 10);
        let mut desc = DXGI_ADAPTER_DESC1::default();
        let hr = f(adapter.as_ptr() as *mut c_void, &mut desc);
        if succeeded(hr) { Ok(desc) } else { Err(hr) }
    }
}

pub fn adapter_check_interface_support(
    adapter: &ComPtr<IDXGIAdapter1>,
    iid: &GUID,
) -> Result<LARGE_INTEGER, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *const GUID, *mut LARGE_INTEGER) -> HRESULT =
            com_vtbl_slot(adapter.as_ptr() as *mut c_void, 9);
        let mut ver = LARGE_INTEGER::default();
        let hr = f(adapter.as_ptr() as *mut c_void, iid, &mut ver);
        if succeeded(hr) { Ok(ver) } else { Err(hr) }
    }
}

pub fn swap_chain_present(sc: &ComPtr<IDXGISwapChain>, sync_interval: UINT, flags: UINT) -> HRESULT {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, UINT, UINT) -> HRESULT =
            com_vtbl_slot(sc.as_ptr() as *mut c_void, 8);
        f(sc.as_ptr() as *mut c_void, sync_interval, flags)
    }
}

pub fn swap_chain_get_buffer<T>(
    sc: &ComPtr<IDXGISwapChain>,
    index: UINT,
    iid: &GUID,
) -> Result<ComPtr<T>, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, UINT, *const GUID, *mut *mut c_void) -> HRESULT =
            com_vtbl_slot(sc.as_ptr() as *mut c_void, 9);
        let mut out = ptr::null_mut();
        let hr = f(sc.as_ptr() as *mut c_void, index, iid, &mut out);
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out as *mut T))
        } else {
            Err(hr)
        }
    }
}

/// Find the Lightning hardware PCI adapter (`0x1234:0x11F1`, non-software).
pub fn find_lightning_adapter(
    factory: &ComPtr<IDXGIFactory1>,
    require_hardware_flag: bool,
) -> Result<Option<(UINT, ComPtr<IDXGIAdapter1>, DXGI_ADAPTER_DESC1)>, HRESULT> {
    for index in 0u32.. {
        match factory_enum_adapters1(factory, index) {
            Ok(candidate) => {
                let desc = adapter_get_desc1(&candidate)?;
                let hw_ok = !require_hardware_flag || (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE) == 0;
                if desc.VendorId == LIGHTNING_VENDOR_ID && desc.DeviceId == LIGHTNING_DEVICE_ID && hw_ok
                {
                    return Ok(Some((index, candidate, desc)));
                }
            }
            Err(hr) if hr == DXGI_ERROR_NOT_FOUND => return Ok(None),
            Err(hr) => return Err(hr),
        }
    }
    Ok(None)
}

/// Open either the Lightning hardware adapter or WARP (`--warp`) and create a D3D11 device.
pub fn open_d3d11_device(
    warp: bool,
    flags: UINT,
    levels: &[UINT],
) -> Result<
    (
        ComPtr<IDXGIFactory1>,
        Option<ComPtr<IDXGIAdapter1>>,
        ComPtr<ID3D11Device>,
        UINT,
        ComPtr<ID3D11DeviceContext>,
    ),
    HRESULT,
> {
    let factory = create_dxgi_factory1()?;
    let adapter = if warp {
        None
    } else {
        match find_lightning_adapter(&factory, false)? {
            Some((_idx, adp, _desc)) => Some(adp),
            None => return Err(DXGI_ERROR_NOT_FOUND),
        }
    };
    let driver_type = if warp {
        D3D_DRIVER_TYPE_WARP
    } else {
        D3D_DRIVER_TYPE_UNKNOWN
    };
    let (dev, achieved, ctx) = d3d11_create_device(adapter.as_ref(), driver_type, flags, levels)?;
    Ok((factory, adapter, dev, achieved, ctx))
}

// --- ID3D11Device method wrappers ---
pub fn dev_create_buffer(
    dev: &ComPtr<ID3D11Device>,
    desc: &D3D11_BUFFER_DESC,
    initial: Option<&D3D11_SUBRESOURCE_DATA>,
) -> Result<ComPtr<ID3D11Buffer>, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const D3D11_BUFFER_DESC,
            *const D3D11_SUBRESOURCE_DATA,
            *mut *mut ID3D11Buffer,
        ) -> HRESULT = com_vtbl_slot(dev.as_ptr() as *mut c_void, 3);
        let mut out = ptr::null_mut();
        let hr = f(
            dev.as_ptr() as *mut c_void,
            desc,
            initial.map_or(ptr::null(), |d| d as *const _),
            &mut out,
        );
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out))
        } else {
            Err(hr)
        }
    }
}

pub fn dev_create_texture2d(
    dev: &ComPtr<ID3D11Device>,
    desc: &D3D11_TEXTURE2D_DESC,
    initial: Option<&D3D11_SUBRESOURCE_DATA>,
) -> Result<ComPtr<ID3D11Texture2D>, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const D3D11_TEXTURE2D_DESC,
            *const D3D11_SUBRESOURCE_DATA,
            *mut *mut ID3D11Texture2D,
        ) -> HRESULT = com_vtbl_slot(dev.as_ptr() as *mut c_void, 5);
        let mut out = ptr::null_mut();
        let hr = f(
            dev.as_ptr() as *mut c_void,
            desc,
            initial.map_or(ptr::null(), |d| d as *const _),
            &mut out,
        );
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out))
        } else {
            Err(hr)
        }
    }
}

pub fn dev_create_srv(
    dev: &ComPtr<ID3D11Device>,
    tex: &ComPtr<ID3D11Texture2D>,
) -> Result<ComPtr<ID3D11ShaderResourceView>, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const c_void,
            *mut *mut ID3D11ShaderResourceView,
        ) -> HRESULT = com_vtbl_slot(dev.as_ptr() as *mut c_void, 7);
        let mut out = ptr::null_mut();
        let hr = f(
            dev.as_ptr() as *mut c_void,
            tex.as_ptr() as *mut c_void,
            ptr::null(),
            &mut out,
        );
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out))
        } else {
            Err(hr)
        }
    }
}

pub fn dev_create_rtv(
    dev: &ComPtr<ID3D11Device>,
    tex: &ComPtr<ID3D11Texture2D>,
) -> Result<ComPtr<ID3D11RenderTargetView>, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const c_void,
            *mut *mut ID3D11RenderTargetView,
        ) -> HRESULT = com_vtbl_slot(dev.as_ptr() as *mut c_void, 9);
        let mut out = ptr::null_mut();
        let hr = f(
            dev.as_ptr() as *mut c_void,
            tex.as_ptr() as *mut c_void,
            ptr::null(),
            &mut out,
        );
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out))
        } else {
            Err(hr)
        }
    }
}

pub fn dev_create_input_layout(
    dev: &ComPtr<ID3D11Device>,
    elements: &[D3D11_INPUT_ELEMENT_DESC],
    vs_bytecode: &[u8],
) -> Result<ComPtr<ID3D11InputLayout>, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const D3D11_INPUT_ELEMENT_DESC,
            UINT,
            *const c_void,
            usize,
            *mut *mut ID3D11InputLayout,
        ) -> HRESULT = com_vtbl_slot(dev.as_ptr() as *mut c_void, 11);
        let mut out = ptr::null_mut();
        let hr = f(
            dev.as_ptr() as *mut c_void,
            elements.as_ptr(),
            elements.len() as UINT,
            vs_bytecode.as_ptr() as *const c_void,
            vs_bytecode.len(),
            &mut out,
        );
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out))
        } else {
            Err(hr)
        }
    }
}

pub fn dev_create_vertex_shader(
    dev: &ComPtr<ID3D11Device>,
    bytecode: &[u8],
) -> Result<ComPtr<ID3D11VertexShader>, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const c_void,
            usize,
            *mut c_void,
            *mut *mut ID3D11VertexShader,
        ) -> HRESULT = com_vtbl_slot(dev.as_ptr() as *mut c_void, 12);
        let mut out = ptr::null_mut();
        let hr = f(
            dev.as_ptr() as *mut c_void,
            bytecode.as_ptr() as *const c_void,
            bytecode.len(),
            ptr::null_mut(),
            &mut out,
        );
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out))
        } else {
            Err(hr)
        }
    }
}

pub fn dev_create_pixel_shader(
    dev: &ComPtr<ID3D11Device>,
    bytecode: &[u8],
) -> Result<ComPtr<ID3D11PixelShader>, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const c_void,
            usize,
            *mut c_void,
            *mut *mut ID3D11PixelShader,
        ) -> HRESULT = com_vtbl_slot(dev.as_ptr() as *mut c_void, 15);
        let mut out = ptr::null_mut();
        let hr = f(
            dev.as_ptr() as *mut c_void,
            bytecode.as_ptr() as *const c_void,
            bytecode.len(),
            ptr::null_mut(),
            &mut out,
        );
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out))
        } else {
            Err(hr)
        }
    }
}

pub fn dev_create_rasterizer_state(
    dev: &ComPtr<ID3D11Device>,
    desc: &D3D11_RASTERIZER_DESC,
) -> Result<ComPtr<ID3D11RasterizerState>, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const D3D11_RASTERIZER_DESC,
            *mut *mut ID3D11RasterizerState,
        ) -> HRESULT = com_vtbl_slot(dev.as_ptr() as *mut c_void, 22);
        let mut out = ptr::null_mut();
        let hr = f(dev.as_ptr() as *mut c_void, desc, &mut out);
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out))
        } else {
            Err(hr)
        }
    }
}

pub fn dev_create_sampler_state(
    dev: &ComPtr<ID3D11Device>,
    desc: &D3D11_SAMPLER_DESC,
) -> Result<ComPtr<ID3D11SamplerState>, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const D3D11_SAMPLER_DESC,
            *mut *mut ID3D11SamplerState,
        ) -> HRESULT = com_vtbl_slot(dev.as_ptr() as *mut c_void, 23);
        let mut out = ptr::null_mut();
        let hr = f(dev.as_ptr() as *mut c_void, desc, &mut out);
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out))
        } else {
            Err(hr)
        }
    }
}

pub fn dev_create_query(
    dev: &ComPtr<ID3D11Device>,
    desc: &D3D11_QUERY_DESC,
) -> Result<ComPtr<ID3D11Query>, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const D3D11_QUERY_DESC,
            *mut *mut ID3D11Query,
        ) -> HRESULT = com_vtbl_slot(dev.as_ptr() as *mut c_void, 24);
        let mut out = ptr::null_mut();
        let hr = f(dev.as_ptr() as *mut c_void, desc, &mut out);
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out))
        } else {
            Err(hr)
        }
    }
}

pub fn dev_get_device_removed_reason(dev: &ComPtr<ID3D11Device>) -> HRESULT {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void) -> HRESULT =
            com_vtbl_slot(dev.as_ptr() as *mut c_void, 39);
        f(dev.as_ptr() as *mut c_void)
    }
}

pub fn tex2d_get_desc(tex: &ComPtr<ID3D11Texture2D>) -> D3D11_TEXTURE2D_DESC {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut D3D11_TEXTURE2D_DESC) =
            com_vtbl_slot(tex.as_ptr() as *mut c_void, 10);
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        f(tex.as_ptr() as *mut c_void, &mut desc);
        desc
    }
}

// --- ID3D11DeviceContext method wrappers ---
pub fn ctx_ps_set_shader_resources(
    ctx: &ComPtr<ID3D11DeviceContext>,
    slot: UINT,
    srv: *mut ID3D11ShaderResourceView,
) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, UINT, UINT, *const *mut ID3D11ShaderResourceView) =
            com_vtbl_slot(ctx.as_ptr() as *mut c_void, 8);
        f(ctx.as_ptr() as *mut c_void, slot, 1, &srv);
    }
}

pub fn ctx_ps_set_shader(ctx: &ComPtr<ID3D11DeviceContext>, ps: *mut ID3D11PixelShader) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut ID3D11PixelShader, *const *mut c_void, UINT) =
            com_vtbl_slot(ctx.as_ptr() as *mut c_void, 9);
        f(ctx.as_ptr() as *mut c_void, ps, ptr::null(), 0);
    }
}

pub fn ctx_ps_set_samplers(
    ctx: &ComPtr<ID3D11DeviceContext>,
    slot: UINT,
    sampler: *mut ID3D11SamplerState,
) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, UINT, UINT, *const *mut ID3D11SamplerState) =
            com_vtbl_slot(ctx.as_ptr() as *mut c_void, 10);
        f(ctx.as_ptr() as *mut c_void, slot, 1, &sampler);
    }
}

pub fn ctx_vs_set_shader(ctx: &ComPtr<ID3D11DeviceContext>, vs: *mut ID3D11VertexShader) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut ID3D11VertexShader, *const *mut c_void, UINT) =
            com_vtbl_slot(ctx.as_ptr() as *mut c_void, 11);
        f(ctx.as_ptr() as *mut c_void, vs, ptr::null(), 0);
    }
}

pub fn ctx_draw_indexed(
    ctx: &ComPtr<ID3D11DeviceContext>,
    index_count: UINT,
    start_index: UINT,
    base_vertex: i32,
) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, UINT, UINT, i32) =
            com_vtbl_slot(ctx.as_ptr() as *mut c_void, 12);
        f(
            ctx.as_ptr() as *mut c_void,
            index_count,
            start_index,
            base_vertex,
        );
    }
}

pub fn ctx_draw(ctx: &ComPtr<ID3D11DeviceContext>, vertex_count: UINT, start_vertex: UINT) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, UINT, UINT) =
            com_vtbl_slot(ctx.as_ptr() as *mut c_void, 13);
        f(ctx.as_ptr() as *mut c_void, vertex_count, start_vertex);
    }
}

pub fn ctx_map(
    ctx: &ComPtr<ID3D11DeviceContext>,
    resource: *mut c_void,
    subresource: UINT,
    map_type: UINT,
    map_flags: UINT,
) -> Result<D3D11_MAPPED_SUBRESOURCE, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            UINT,
            UINT,
            UINT,
            *mut D3D11_MAPPED_SUBRESOURCE,
        ) -> HRESULT = com_vtbl_slot(ctx.as_ptr() as *mut c_void, 14);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let hr = f(
            ctx.as_ptr() as *mut c_void,
            resource,
            subresource,
            map_type,
            map_flags,
            &mut mapped,
        );
        if succeeded(hr) { Ok(mapped) } else { Err(hr) }
    }
}

pub fn ctx_unmap(ctx: &ComPtr<ID3D11DeviceContext>, resource: *mut c_void, subresource: UINT) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, UINT) =
            com_vtbl_slot(ctx.as_ptr() as *mut c_void, 15);
        f(ctx.as_ptr() as *mut c_void, resource, subresource);
    }
}

pub fn ctx_ia_set_input_layout(ctx: &ComPtr<ID3D11DeviceContext>, layout: *mut ID3D11InputLayout) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut ID3D11InputLayout) =
            com_vtbl_slot(ctx.as_ptr() as *mut c_void, 17);
        f(ctx.as_ptr() as *mut c_void, layout);
    }
}

pub fn ctx_ia_set_vertex_buffer(
    ctx: &ComPtr<ID3D11DeviceContext>,
    slot: UINT,
    buf: *mut ID3D11Buffer,
    stride: UINT,
    offset: UINT,
) {
    unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            UINT,
            UINT,
            *const *mut ID3D11Buffer,
            *const UINT,
            *const UINT,
        ) = com_vtbl_slot(ctx.as_ptr() as *mut c_void, 18);
        f(ctx.as_ptr() as *mut c_void, slot, 1, &buf, &stride, &offset);
    }
}

pub fn ctx_ia_set_index_buffer(
    ctx: &ComPtr<ID3D11DeviceContext>,
    buf: *mut ID3D11Buffer,
    format: UINT,
    offset: UINT,
) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut ID3D11Buffer, UINT, UINT) =
            com_vtbl_slot(ctx.as_ptr() as *mut c_void, 19);
        f(ctx.as_ptr() as *mut c_void, buf, format, offset);
    }
}

pub fn ctx_ia_set_primitive_topology(ctx: &ComPtr<ID3D11DeviceContext>, topology: UINT) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, UINT) =
            com_vtbl_slot(ctx.as_ptr() as *mut c_void, 24);
        f(ctx.as_ptr() as *mut c_void, topology);
    }
}

pub fn ctx_end(ctx: &ComPtr<ID3D11DeviceContext>, query: &ComPtr<ID3D11Query>) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void) =
            com_vtbl_slot(ctx.as_ptr() as *mut c_void, 28);
        f(ctx.as_ptr() as *mut c_void, query.as_ptr() as *mut c_void);
    }
}

pub fn ctx_get_data(
    ctx: &ComPtr<ID3D11DeviceContext>,
    query: &ComPtr<ID3D11Query>,
    data: *mut c_void,
    size: UINT,
    flags: UINT,
) -> HRESULT {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, UINT, UINT) -> HRESULT =
            com_vtbl_slot(ctx.as_ptr() as *mut c_void, 29);
        f(
            ctx.as_ptr() as *mut c_void,
            query.as_ptr() as *mut c_void,
            data,
            size,
            flags,
        )
    }
}

pub fn ctx_om_set_render_targets(
    ctx: &ComPtr<ID3D11DeviceContext>,
    rtv: Option<&ComPtr<ID3D11RenderTargetView>>,
) {
    unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            UINT,
            *const *mut ID3D11RenderTargetView,
            *mut c_void,
        ) = com_vtbl_slot(ctx.as_ptr() as *mut c_void, 33);
        match rtv {
            Some(v) => {
                let p = v.as_ptr();
                f(ctx.as_ptr() as *mut c_void, 1, &p, ptr::null_mut());
            }
            None => f(ctx.as_ptr() as *mut c_void, 0, ptr::null(), ptr::null_mut()),
        }
    }
}

pub fn ctx_rs_set_state(ctx: &ComPtr<ID3D11DeviceContext>, state: *mut ID3D11RasterizerState) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut ID3D11RasterizerState) =
            com_vtbl_slot(ctx.as_ptr() as *mut c_void, 43);
        f(ctx.as_ptr() as *mut c_void, state);
    }
}

pub fn ctx_rs_set_viewport(ctx: &ComPtr<ID3D11DeviceContext>, vp: &D3D11_VIEWPORT) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, UINT, *const D3D11_VIEWPORT) =
            com_vtbl_slot(ctx.as_ptr() as *mut c_void, 44);
        f(ctx.as_ptr() as *mut c_void, 1, vp);
    }
}

pub fn ctx_copy_subresource_region(
    ctx: &ComPtr<ID3D11DeviceContext>,
    dst: *mut c_void,
    dst_sub: UINT,
    dst_x: UINT,
    dst_y: UINT,
    dst_z: UINT,
    src: *mut c_void,
    src_sub: UINT,
    src_box: Option<&D3D11_BOX>,
) {
    unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            UINT,
            UINT,
            UINT,
            UINT,
            *mut c_void,
            UINT,
            *const D3D11_BOX,
        ) = com_vtbl_slot(ctx.as_ptr() as *mut c_void, 46);
        f(
            ctx.as_ptr() as *mut c_void,
            dst,
            dst_sub,
            dst_x,
            dst_y,
            dst_z,
            src,
            src_sub,
            src_box.map_or(ptr::null(), |b| b as *const _),
        );
    }
}

pub fn ctx_copy_resource(ctx: &ComPtr<ID3D11DeviceContext>, dst: *mut c_void, src: *mut c_void) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) =
            com_vtbl_slot(ctx.as_ptr() as *mut c_void, 47);
        f(ctx.as_ptr() as *mut c_void, dst, src);
    }
}

pub fn ctx_clear_rtv(
    ctx: &ComPtr<ID3D11DeviceContext>,
    rtv: &ComPtr<ID3D11RenderTargetView>,
    color: &[f32; 4],
) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut ID3D11RenderTargetView, *const f32) =
            com_vtbl_slot(ctx.as_ptr() as *mut c_void, 50);
        f(ctx.as_ptr() as *mut c_void, rtv.as_ptr(), color.as_ptr());
    }
}

pub fn ctx_resolve_subresource(
    ctx: &ComPtr<ID3D11DeviceContext>,
    dst: *mut c_void,
    dst_sub: UINT,
    src: *mut c_void,
    src_sub: UINT,
    format: UINT,
) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, UINT, *mut c_void, UINT, UINT) =
            com_vtbl_slot(ctx.as_ptr() as *mut c_void, 57);
        f(ctx.as_ptr() as *mut c_void, dst, dst_sub, src, src_sub, format);
    }
}

pub fn ctx_clear_state(ctx: &ComPtr<ID3D11DeviceContext>) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void) =
            com_vtbl_slot(ctx.as_ptr() as *mut c_void, 110);
        f(ctx.as_ptr() as *mut c_void);
    }
}

pub fn ctx_flush(ctx: &ComPtr<ID3D11DeviceContext>) {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void) =
            com_vtbl_slot(ctx.as_ptr() as *mut c_void, 111);
        f(ctx.as_ptr() as *mut c_void);
    }
}

/// Wait on a `D3D11_QUERY_EVENT` until the GPU completes or `timeout_ms` expires.
pub fn wait_for_gpu_event(
    dev: &ComPtr<ID3D11Device>,
    ctx: &ComPtr<ID3D11DeviceContext>,
    timeout_ms: u64,
) -> Result<(), HRESULT> {
    let desc = D3D11_QUERY_DESC {
        Query: D3D11_QUERY_EVENT,
        MiscFlags: 0,
    };
    let query = dev_create_query(dev, &desc)?;
    ctx_end(ctx, &query);
    ctx_flush(ctx);
    let mut done: BOOL = 0;
    let deadline = unsafe { sys::GetTickCount64() } + timeout_ms;
    while ctx_get_data(
        ctx,
        &query,
        &mut done as *mut BOOL as *mut c_void,
        core::mem::size_of::<BOOL>() as UINT,
        0,
    ) != S_OK
        || done == 0
    {
        if unsafe { sys::GetTickCount64() } > deadline {
            return Err(E_FAIL);
        }
        unsafe { sys::SwitchToThread() };
    }
    Ok(())
}

/// Drain pending Win32 messages on the current thread.
pub fn pump_messages() {
    let mut msg = MSG::default();
    unsafe {
        while sys::PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            sys::TranslateMessage(&msg);
            sys::DispatchMessageW(&msg);
        }
    }
}

/// Standard `vs_4_0` pass-through triangle vertex shader DXBC (`POSITION` float4, `COLOR` float4).
/// Exact bytecode from `lightning/direct3d-umd/target/tests/tri_vs_4_0.h`.
pub const TRI_VS_4_0: [u8; 320] = [
    68, 88, 66, 67, 97, 176, 115, 92, 95, 18, 113, 92, 95, 52, 139, 63, 171, 185, 4, 206, 1, 0,
    0, 0, 64, 1, 0, 0, 3, 0, 0, 0, 44, 0, 0, 0, 124, 0, 0, 0, 208, 0, 0, 0, 73, 83, 71, 78, 72,
    0, 0, 0, 2, 0, 0, 0, 8, 0, 0, 0, 56, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0,
    15, 15, 0, 0, 65, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 1, 0, 0, 0, 15, 15, 0, 0, 80,
    79, 83, 73, 84, 73, 79, 78, 0, 67, 79, 76, 79, 82, 0, 171, 79, 83, 71, 78, 76, 0, 0, 0, 2, 0,
    0, 0, 8, 0, 0, 0, 56, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 15, 0, 0, 0,
    68, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 1, 0, 0, 0, 15, 0, 0, 0, 83, 86, 95, 80, 79,
    83, 73, 84, 73, 79, 78, 0, 67, 79, 76, 79, 82, 0, 171, 171, 83, 72, 68, 82, 104, 0, 0, 0, 64,
    0, 1, 0, 26, 0, 0, 0, 95, 0, 0, 3, 242, 16, 16, 0, 0, 0, 0, 0, 95, 0, 0, 3, 242, 16, 16, 0,
    1, 0, 0, 0, 103, 0, 0, 4, 242, 32, 16, 0, 0, 0, 0, 0, 1, 0, 0, 0, 101, 0, 0, 3, 242, 32, 16,
    0, 1, 0, 0, 0, 54, 0, 0, 5, 242, 32, 16, 0, 0, 0, 0, 0, 70, 30, 16, 0, 0, 0, 0, 0, 54, 0, 0,
    5, 242, 32, 16, 0, 1, 0, 0, 0, 70, 30, 16, 0, 1, 0, 0, 0, 62, 0, 0, 1,
];

/// Standard `ps_4_0` pass-through triangle pixel shader DXBC (`COLOR` float4 -> `SV_Target`).
/// Exact bytecode from `lightning/direct3d-umd/target/tests/tri_ps_4_0.h`.
pub const TRI_PS_4_0: [u8; 244] = [
    68, 88, 66, 67, 89, 62, 128, 137, 52, 137, 121, 63, 223, 129, 145, 249, 18, 101, 85, 245, 1,
    0, 0, 0, 244, 0, 0, 0, 3, 0, 0, 0, 44, 0, 0, 0, 128, 0, 0, 0, 180, 0, 0, 0, 73, 83, 71, 78,
    76, 0, 0, 0, 2, 0, 0, 0, 8, 0, 0, 0, 56, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0, 0, 0,
    0, 0, 15, 0, 0, 0, 68, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 1, 0, 0, 0, 15, 15, 0, 0,
    83, 86, 95, 80, 79, 83, 73, 84, 73, 79, 78, 0, 67, 79, 76, 79, 82, 0, 171, 171, 79, 83, 71,
    78, 44, 0, 0, 0, 1, 0, 0, 0, 8, 0, 0, 0, 32, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0,
    0, 0, 0, 15, 0, 0, 0, 83, 86, 95, 84, 97, 114, 103, 101, 116, 0, 171, 171, 83, 72, 68, 82,
    56, 0, 0, 0, 64, 0, 0, 0, 14, 0, 0, 0, 98, 16, 0, 3, 242, 16, 16, 0, 1, 0, 0, 0, 101, 0, 0,
    3, 242, 32, 16, 0, 0, 0, 0, 0, 54, 0, 0, 5, 242, 32, 16, 0, 0, 0, 0, 0, 70, 30, 16, 0, 1, 0,
    0, 0, 62, 0, 0, 1,
];

/// Vertex matching `TRI_VS_4_0` input layout (`POSITION` + `COLOR`, float4 each).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TriVertex {
    pub position: [f32; 4],
    pub color: [f32; 4],
}

pub fn make_triangle_vertices(half_extent: f32, draw_color: [u8; 4]) -> [TriVertex; 3] {
    let color = [
        draw_color[0] as f32 / 255.0,
        draw_color[1] as f32 / 255.0,
        draw_color[2] as f32 / 255.0,
        draw_color[3] as f32 / 255.0,
    ];
    [
        TriVertex {
            position: [-half_extent, -half_extent, 0.5, 1.0],
            color,
        },
        TriVertex {
            position: [0.0, half_extent, 0.5, 1.0],
            color,
        },
        TriVertex {
            position: [half_extent, -half_extent, 0.5, 1.0],
            color,
        },
    ]
}

/// Bind `TRI_VS_4_0`/`TRI_PS_4_0` pipeline and immutable vertex buffer onto a D3D11 context.
pub fn bind_triangle_pipeline(
    dev: &ComPtr<ID3D11Device>,
    ctx: &ComPtr<ID3D11DeviceContext>,
    half_extent: f32,
    draw_color: [u8; 4],
) -> Result<(), (&'static str, HRESULT)> {
    let vertices = make_triangle_vertices(half_extent, draw_color);
    let buf_desc = D3D11_BUFFER_DESC {
        ByteWidth: core::mem::size_of_val(&vertices) as UINT,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_VERTEX_BUFFER,
        ..Default::default()
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: vertices.as_ptr() as *const c_void,
        ..Default::default()
    };
    let vb = dev_create_buffer(dev, &buf_desc, Some(&init))
        .map_err(|hr| ("CreateBuffer(vertex)", hr))?;

    let elements = [
        D3D11_INPUT_ELEMENT_DESC {
            SemanticName: c"POSITION".as_ptr(),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 0,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
        D3D11_INPUT_ELEMENT_DESC {
            SemanticName: c"COLOR".as_ptr(),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 16,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
    ];
    let layout = dev_create_input_layout(dev, &elements, &TRI_VS_4_0)
        .map_err(|hr| ("CreateInputLayout", hr))?;
    let vs = dev_create_vertex_shader(dev, &TRI_VS_4_0)
        .map_err(|hr| ("CreateVertexShader", hr))?;
    let ps = dev_create_pixel_shader(dev, &TRI_PS_4_0)
        .map_err(|hr| ("CreatePixelShader", hr))?;
    let raster_desc = D3D11_RASTERIZER_DESC {
        FillMode: D3D11_FILL_SOLID,
        CullMode: D3D11_CULL_NONE,
        DepthClipEnable: 1,
        ..Default::default()
    };
    let raster = dev_create_rasterizer_state(dev, &raster_desc)
        .map_err(|hr| ("CreateRasterizerState", hr))?;

    ctx_ia_set_vertex_buffer(
        ctx,
        0,
        vb.as_ptr(),
        core::mem::size_of::<TriVertex>() as UINT,
        0,
    );
    ctx_ia_set_input_layout(ctx, layout.as_ptr());
    ctx_ia_set_primitive_topology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ctx_vs_set_shader(ctx, vs.as_ptr());
    ctx_ps_set_shader(ctx, ps.as_ptr());
    ctx_rs_set_state(ctx, raster.as_ptr());
    Ok(())
}

/// Create a hardware-only `ID3D11Device` + immediate context (no WARP fallback).
pub fn create_hardware_d3d11_device(
    flags: UINT,
    levels: &[UINT],
) -> Result<(ComPtr<ID3D11Device>, UINT, ComPtr<ID3D11DeviceContext>), HRESULT> {
    unsafe {
        let (_m, func): (HMODULE, PfnD3d11CreateDevice) =
            load_proc("d3d11.dll", "D3D11CreateDevice")?;
        let mut dev = ptr::null_mut();
        let mut ctx = ptr::null_mut();
        let mut achieved = 0u32;
        let hr = func(
            ptr::null_mut(),
            D3D_DRIVER_TYPE_HARDWARE,
            ptr::null_mut(),
            flags,
            if levels.is_empty() { ptr::null() } else { levels.as_ptr() },
            levels.len() as UINT,
            D3D11_SDK_VERSION,
            &mut dev,
            &mut achieved,
            &mut ctx,
        );
        if succeeded(hr) && !dev.is_null() && !ctx.is_null() {
            Ok((ComPtr::from_raw(dev), achieved, ComPtr::from_raw(ctx)))
        } else {
            Err(if failed(hr) { hr } else { E_FAIL })
        }
    }
}

/// `IDXGIDevice::GetAdapter` (vtable slot 7).
pub fn dxgi_device_get_adapter(dxgi: &ComPtr<IDXGIDevice>) -> Result<ComPtr<IDXGIAdapter>, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut *mut IDXGIAdapter) -> HRESULT =
            com_vtbl_slot(dxgi.as_ptr() as *mut c_void, 7);
        let mut out = ptr::null_mut();
        let hr = f(dxgi.as_ptr() as *mut c_void, &mut out);
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out))
        } else {
            Err(if failed(hr) { hr } else { E_FAIL })
        }
    }
}

/// `IDXGIAdapter::GetDesc` (vtable slot 8).
pub fn dxgi_adapter_get_desc(adapter: &ComPtr<IDXGIAdapter>) -> Result<DXGI_ADAPTER_DESC, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut DXGI_ADAPTER_DESC) -> HRESULT =
            com_vtbl_slot(adapter.as_ptr() as *mut c_void, 8);
        let mut desc = DXGI_ADAPTER_DESC::default();
        let hr = f(adapter.as_ptr() as *mut c_void, &mut desc);
        if succeeded(hr) { Ok(desc) } else { Err(hr) }
    }
}

/// `IDXGIObject::GetParent` (vtable slot 6).
pub fn dxgi_object_get_parent<T, U>(obj: &ComPtr<T>, iid: &GUID) -> Result<ComPtr<U>, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT =
            com_vtbl_slot(obj.as_ptr() as *mut c_void, 6);
        let mut out = ptr::null_mut();
        let hr = f(obj.as_ptr() as *mut c_void, iid, &mut out);
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out as *mut U))
        } else {
            Err(if failed(hr) { hr } else { E_FAIL })
        }
    }
}

/// `IDXGIFactory2::CreateSwapChainForHwnd` (vtable slot 15).
pub fn factory2_create_swap_chain_for_hwnd(
    factory: &ComPtr<IDXGIFactory2>,
    device: &ComPtr<ID3D11Device>,
    hwnd: HWND,
    desc: &DXGI_SWAP_CHAIN_DESC1,
) -> Result<ComPtr<IDXGISwapChain1>, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            HWND,
            *const DXGI_SWAP_CHAIN_DESC1,
            *const c_void,
            *mut c_void,
            *mut *mut IDXGISwapChain1,
        ) -> HRESULT = com_vtbl_slot(factory.as_ptr() as *mut c_void, 15);
        let mut out = ptr::null_mut();
        let hr = f(
            factory.as_ptr() as *mut c_void,
            device.as_ptr() as *mut c_void,
            hwnd,
            desc,
            ptr::null(),
            ptr::null_mut(),
            &mut out,
        );
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out))
        } else {
            Err(if failed(hr) { hr } else { E_FAIL })
        }
    }
}

/// `IDXGISwapChain1::Present` (vtable slot 8) & `GetBuffer` (vtable slot 9).
pub fn swap_chain1_present(sc: &ComPtr<IDXGISwapChain1>, sync_interval: UINT, flags: UINT) -> HRESULT {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, UINT, UINT) -> HRESULT =
            com_vtbl_slot(sc.as_ptr() as *mut c_void, 8);
        f(sc.as_ptr() as *mut c_void, sync_interval, flags)
    }
}

pub fn swap_chain1_get_buffer<T>(
    sc: &ComPtr<IDXGISwapChain1>,
    index: UINT,
    iid: &GUID,
) -> Result<ComPtr<T>, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, UINT, *const GUID, *mut *mut c_void) -> HRESULT =
            com_vtbl_slot(sc.as_ptr() as *mut c_void, 9);
        let mut out = ptr::null_mut();
        let hr = f(sc.as_ptr() as *mut c_void, index, iid, &mut out);
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out as *mut T))
        } else {
            Err(if failed(hr) { hr } else { E_FAIL })
        }
    }
}

/// `IDXGISwapChain2::SetMaximumFrameLatency` (slot 31) & `GetFrameLatencyWaitableObject` (slot 33).
pub fn swap_chain2_set_max_latency(sc: &ComPtr<IDXGISwapChain2>, max_latency: UINT) -> HRESULT {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, UINT) -> HRESULT =
            com_vtbl_slot(sc.as_ptr() as *mut c_void, 31);
        f(sc.as_ptr() as *mut c_void, max_latency)
    }
}

pub fn swap_chain2_get_waitable_object(sc: &ComPtr<IDXGISwapChain2>) -> HANDLE {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void) -> HANDLE =
            com_vtbl_slot(sc.as_ptr() as *mut c_void, 33);
        f(sc.as_ptr() as *mut c_void)
    }
}

/// `IDXGIResource::GetSharedHandle` (vtable slot 8).
pub fn dxgi_resource_get_shared_handle(res: &ComPtr<IDXGIResource>) -> Result<HANDLE, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut HANDLE) -> HRESULT =
            com_vtbl_slot(res.as_ptr() as *mut c_void, 8);
        let mut h = ptr::null_mut();
        let hr = f(res.as_ptr() as *mut c_void, &mut h);
        if succeeded(hr) { Ok(h) } else { Err(hr) }
    }
}

/// `IDXGIResource1::CreateSharedHandle` (vtable slot 13).
pub fn dxgi_resource1_create_shared_handle(
    res: &ComPtr<IDXGIResource1>,
    access: DWORD,
) -> Result<HANDLE, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const c_void,
            DWORD,
            *const WCHAR,
            *mut HANDLE,
        ) -> HRESULT = com_vtbl_slot(res.as_ptr() as *mut c_void, 13);
        let mut h = ptr::null_mut();
        let hr = f(res.as_ptr() as *mut c_void, ptr::null(), access, ptr::null(), &mut h);
        if succeeded(hr) { Ok(h) } else { Err(hr) }
    }
}

/// `IDXGIKeyedMutex::AcquireSync` (slot 8) & `ReleaseSync` (slot 9).
pub fn keyed_mutex_acquire(mutex: &ComPtr<IDXGIKeyedMutex>, key: u64, timeout_ms: DWORD) -> HRESULT {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, u64, DWORD) -> HRESULT =
            com_vtbl_slot(mutex.as_ptr() as *mut c_void, 8);
        f(mutex.as_ptr() as *mut c_void, key, timeout_ms)
    }
}

pub fn keyed_mutex_release(mutex: &ComPtr<IDXGIKeyedMutex>, key: u64) -> HRESULT {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, u64) -> HRESULT =
            com_vtbl_slot(mutex.as_ptr() as *mut c_void, 9);
        f(mutex.as_ptr() as *mut c_void, key)
    }
}

/// `ID3D11Device::OpenSharedResource` (vtable slot 28).
pub fn dev_open_shared_resource<T>(
    dev: &ComPtr<ID3D11Device>,
    handle: HANDLE,
    iid: &GUID,
) -> Result<ComPtr<T>, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, HANDLE, *const GUID, *mut *mut c_void) -> HRESULT =
            com_vtbl_slot(dev.as_ptr() as *mut c_void, 28);
        let mut out = ptr::null_mut();
        let hr = f(dev.as_ptr() as *mut c_void, handle, iid, &mut out);
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out as *mut T))
        } else {
            Err(if failed(hr) { hr } else { E_FAIL })
        }
    }
}

/// `ID3D11Device1::OpenSharedResource1` (vtable slot 48).
pub fn dev1_open_shared_resource1<T>(
    dev1: &ComPtr<ID3D11Device1>,
    handle: HANDLE,
    iid: &GUID,
) -> Result<ComPtr<T>, HRESULT> {
    unsafe {
        let f: unsafe extern "system" fn(*mut c_void, HANDLE, *const GUID, *mut *mut c_void) -> HRESULT =
            com_vtbl_slot(dev1.as_ptr() as *mut c_void, 48);
        let mut out = ptr::null_mut();
        let hr = f(dev1.as_ptr() as *mut c_void, handle, iid, &mut out);
        if succeeded(hr) && !out.is_null() {
            Ok(ComPtr::from_raw(out as *mut T))
        } else {
            Err(if failed(hr) { hr } else { E_FAIL })
        }
    }
}

/// Bounded `D3D11_QUERY_EVENT` GPU completion wait returning `HRESULT_FROM_WIN32(WAIT_TIMEOUT)` on timeout.
pub fn complete_gpu_event(
    dev: &ComPtr<ID3D11Device>,
    ctx: &ComPtr<ID3D11DeviceContext>,
    timeout_ms: u64,
) -> HRESULT {
    let desc = D3D11_QUERY_DESC {
        Query: D3D11_QUERY_EVENT,
        MiscFlags: 0,
    };
    let query = match dev_create_query(dev, &desc) {
        Ok(q) => q,
        Err(hr) => return hr,
    };
    ctx_end(ctx, &query);
    ctx_flush(ctx);
    let end = unsafe { sys::GetTickCount64() } + timeout_ms;
    loop {
        let hr = ctx_get_data(ctx, &query, ptr::null_mut(), 0, 0);
        if hr != S_FALSE {
            return hr;
        }
        if unsafe { sys::GetTickCount64() } >= end {
            return hresult_from_win32(WAIT_TIMEOUT);
        }
        unsafe { sys::Sleep(1) };
    }
}

/// Generate the deterministic 32-bit BGRA validation pixel pattern shared by shared-resource probes.
pub fn generate_shared_pixel_pattern(width: u32, height: u32) -> Vec<u32> {
    (0..(width * height))
        .map(|i| 0xFF00_0000u32 | (i.wrapping_mul(3197) & 0x00FF_FFFF))
        .collect()
}

/// Copy a `width x height` 32-bit texture to a staging surface, wait for GPU completion,
/// map with `DO_NOT_WAIT`, and count mismatches against `expected`.
/// Returns `Ok((mismatches, first_actual_pixel))`.
pub fn verify_u32_texture_readback(
    dev: &ComPtr<ID3D11Device>,
    ctx: &ComPtr<ID3D11DeviceContext>,
    image: &ComPtr<ID3D11Texture2D>,
    expected: &[u32],
    timeout_ms: u64,
) -> Result<(u32, u32), (&'static str, HRESULT)> {
    let mut desc = tex2d_get_desc(image);
    let (w, h) = (desc.Width as usize, desc.Height as usize);
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.MiscFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    let staging = dev_create_texture2d(dev, &desc, None).map_err(|hr| ("staging", hr))?;
    ctx_copy_resource(
        ctx,
        staging.as_ptr() as *mut c_void,
        image.as_ptr() as *mut c_void,
    );
    let wait_hr = complete_gpu_event(dev, ctx, timeout_ms);
    if failed(wait_hr) {
        return Err(("complete", wait_hr));
    }
    let mapped = ctx_map(
        ctx,
        staging.as_ptr() as *mut c_void,
        0,
        D3D11_MAP_READ,
        D3D11_MAP_FLAG_DO_NOT_WAIT,
    )
    .map_err(|hr| ("readback", hr))?;
    if mapped.pData.is_null() || (mapped.RowPitch as usize) < w * 4 {
        ctx_unmap(ctx, staging.as_ptr() as *mut c_void, 0);
        return Err(("readback_layout", E_FAIL));
    }
    let pitch = mapped.RowPitch as usize;
    let base = mapped.pData as *const u8;
    let mut mismatches = 0u32;
    let first = unsafe { *(base as *const u32) };
    for y in 0..h {
        let row = unsafe { core::slice::from_raw_parts(base.add(y * pitch) as *const u32, w) };
        for x in 0..w {
            if row[x] != expected[y * w + x] {
                mismatches += 1;
            }
        }
    }
    ctx_unmap(ctx, staging.as_ptr() as *mut c_void, 0);
    Ok((mismatches, first))
}

/// Optional `--output <path>` line emitter shared across validation probes.
pub struct OutputLog {
    file: Option<std::fs::File>,
}

impl OutputLog {
    pub fn open_optional(path: Option<&str>) -> std::io::Result<Self> {
        let file = match path {
            Some(p) => Some(std::fs::File::create(p)?),
            None => None,
        };
        Ok(Self { file })
    }
    pub fn line(&mut self, msg: &str) {
        use std::io::Write;
        if let Some(f) = self.file.as_mut() {
            let _ = writeln!(f, "{msg}");
            let _ = f.flush();
        } else {
            println!("{msg}");
        }
    }
}

/// Extract `--output <path>` from CLI arguments.
pub fn find_output_arg(args: &[String]) -> Option<&str> {
    args.windows(2)
        .find(|w| w[0] == "--output")
        .map(|w| w[1].as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_dxbc_containers_have_valid_magic_and_declared_length() {
        assert_eq!(&TRI_VS_4_0[..4], b"DXBC");
        assert_eq!(
            u32::from_le_bytes(TRI_VS_4_0[24..28].try_into().unwrap()) as usize,
            TRI_VS_4_0.len()
        );
        assert_eq!(&TRI_PS_4_0[..4], b"DXBC");
        assert_eq!(
            u32::from_le_bytes(TRI_PS_4_0[24..28].try_into().unwrap()) as usize,
            TRI_PS_4_0.len()
        );
    }

    #[test]
    fn triangle_vertex_layout_matches_input_elements() {
        assert_eq!(core::mem::size_of::<TriVertex>(), 32);
        let verts = make_triangle_vertices(0.5, [64, 128, 192, 255]);
        assert_eq!(verts[1].position, [0.0, 0.5, 0.5, 1.0]);
        assert!((verts[0].color[3] - 1.0).abs() < 1e-6);
    }
}
