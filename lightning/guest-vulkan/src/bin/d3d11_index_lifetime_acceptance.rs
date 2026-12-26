//! Module: lightning.guest_vulkan.d3d11_index_lifetime_acceptance
//! Purpose: Exercise hardware indexed draws followed by discard and early release.
//! Created: 2026-12-25
//! Architecture: Pure-Rust replacement for `d3d11_index_lifetime_acceptance.c`.
//! Dynamically loads `d3d11.dll` and `d3dcompiler_47.dll` on Windows and dispatches
//! COM vtables for `ID3D11Device` / `ID3D11DeviceContext` / `ID3D10Blob`, verifying
//! 32x32 green RGBA readback across 16 batches x 64 indexed draws with MAP_WRITE_DISCARD.

#![allow(non_camel_case_types, non_snake_case)]

use lightning_guest_vulkan::acceptance_common::{
    com_release, com_vtbl_slot, sys, to_wide, verify_rgba_buffer, E_FAIL, HMODULE, HRESULT,
    LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use std::ffi::c_void;
use std::ptr::{null, null_mut};

const TARGET_SIZE: u32 = 32;
const BATCH_COUNT: u32 = 16;
const DRAWS_PER_BATCH: u32 = 64;
const D3D_DRIVER_TYPE_HARDWARE: u32 = 1;
const D3D_FEATURE_LEVEL_10_1: u32 = 0xa100;
const D3D11_SDK_VERSION: u32 = 7;
const DXGI_FORMAT_R8G8B8A8_UNORM: u32 = 28;
const DXGI_FORMAT_R16_UINT: u32 = 57;
const D3D11_USAGE_DEFAULT: u32 = 0;
const D3D11_USAGE_DYNAMIC: u32 = 2;
const D3D11_USAGE_STAGING: u32 = 3;
const D3D11_BIND_INDEX_BUFFER: u32 = 0x2;
const D3D11_BIND_RENDER_TARGET: u32 = 0x20;
const D3D11_CPU_ACCESS_WRITE: u32 = 0x1_0000;
const D3D11_CPU_ACCESS_READ: u32 = 0x2_0000;
const D3D11_FILL_SOLID: u32 = 3;
const D3D11_CULL_NONE: u32 = 1;
const D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST: u32 = 4;
const D3D11_MAP_READ: u32 = 1;
const D3D11_MAP_WRITE_DISCARD: u32 = 4;

const VS_SOURCE: &[u8] = b"float4 main(uint id:SV_VertexID):SV_Position { float2 p[3]={float2(-1,-1),float2(-1,3),float2(3,-1)};return float4(p[id],0,1);}";
const PS_SOURCE: &[u8] = b"float4 main():SV_Target { return float4(0,1,0,1); }";
const INDICES: [u16; 3] = [0, 1, 2];
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const GREEN_RGBA: [u8; 4] = [0, 255, 0, 255];

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DXGI_SAMPLE_DESC {
    Count: u32,
    Quality: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct D3D11_TEXTURE2D_DESC {
    Width: u32,
    Height: u32,
    MipLevels: u32,
    ArraySize: u32,
    Format: u32,
    SampleDesc: DXGI_SAMPLE_DESC,
    Usage: u32,
    BindFlags: u32,
    CPUAccessFlags: u32,
    MiscFlags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct D3D11_BUFFER_DESC {
    ByteWidth: u32,
    Usage: u32,
    BindFlags: u32,
    CPUAccessFlags: u32,
    MiscFlags: u32,
    StructureByteStride: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct D3D11_RASTERIZER_DESC {
    FillMode: u32,
    CullMode: u32,
    FrontCounterClockwise: i32,
    DepthBias: i32,
    DepthBiasClamp: f32,
    SlopeScaledDepthBias: f32,
    DepthClipEnable: i32,
    ScissorEnable: i32,
    MultisampleEnable: i32,
    AntialiasedLineEnable: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct D3D11_VIEWPORT {
    TopLeftX: f32,
    TopLeftY: f32,
    Width: f32,
    Height: f32,
    MinDepth: f32,
    MaxDepth: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct D3D11_MAPPED_SUBRESOURCE {
    pData: *mut c_void,
    RowPitch: u32,
    DepthPitch: u32,
}

impl Default for D3D11_MAPPED_SUBRESOURCE {
    fn default() -> Self {
        Self {
            pData: null_mut(),
            RowPitch: 0,
            DepthPitch: 0,
        }
    }
}

fn verify_green_surface(data: &[u8], row_pitch: usize, size: usize) -> bool {
    for y in 0..size {
        let start = y * row_pitch;
        let end = start + size * 4;
        if end > data.len() {
            return false;
        }
        if verify_rgba_buffer(&data[start..end], GREEN_RGBA).is_err() {
            return false;
        }
    }
    true
}

fn run_d3d11_stress() -> (HRESULT, u32, u32) {
    let mut completed = 0u32;
    let mut step = 0u32;
    let mut status: HRESULT;

    unsafe {
        let d3d11_w = to_wide("d3d11.dll");
        let comp_w = to_wide("d3dcompiler_47.dll");
        let d3d11: HMODULE = sys::LoadLibraryExW(d3d11_w.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        let compiler: HMODULE = sys::LoadLibraryExW(comp_w.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if d3d11.is_null() || compiler.is_null() {
            if !compiler.is_null() {
                let _ = sys::FreeLibrary(compiler);
            }
            if !d3d11.is_null() {
                let _ = sys::FreeLibrary(d3d11);
            }
            return (E_FAIL, 0, line!());
        }
        let create_dev_p = sys::GetProcAddress(d3d11, b"D3D11CreateDevice\0".as_ptr());
        let compile_p = sys::GetProcAddress(compiler, b"D3DCompile\0".as_ptr());
        if create_dev_p.is_null() || compile_p.is_null() {
            let _ = sys::FreeLibrary(compiler);
            let _ = sys::FreeLibrary(d3d11);
            return (E_FAIL, 0, line!());
        }

        type FnCreateDevice = unsafe extern "system" fn(
            *mut c_void, u32, HMODULE, u32, *const u32, u32, u32,
            *mut *mut c_void, *mut u32, *mut *mut c_void,
        ) -> HRESULT;
        type FnCompile = unsafe extern "system" fn(
            *const c_void, usize, *const u8, *const c_void, *const c_void,
            *const u8, *const u8, u32, u32, *mut *mut c_void, *mut *mut c_void,
        ) -> HRESULT;

        let create_device: FnCreateDevice = core::mem::transmute(create_dev_p);
        let d3d_compile: FnCompile = core::mem::transmute(compile_p);

        let mut device: *mut c_void = null_mut();
        let mut context: *mut c_void = null_mut();
        let mut target: *mut c_void = null_mut();
        let mut staging: *mut c_void = null_mut();
        let mut view: *mut c_void = null_mut();
        let mut vs: *mut c_void = null_mut();
        let mut ps: *mut c_void = null_mut();
        let mut raster: *mut c_void = null_mut();
        let mut buffer: *mut c_void = null_mut();
        let mut vs_blob: *mut c_void = null_mut();
        let mut ps_blob: *mut c_void = null_mut();
        let mut errors: *mut c_void = null_mut();

        macro_rules! try_hr {
            ($call:expr) => {{
                status = $call;
                if status < 0 {
                    step = line!();
                    break;
                }
            }};
        }

        loop {
            let requested = D3D_FEATURE_LEVEL_10_1;
            let mut obtained = 0u32;
            try_hr!(create_device(
                null_mut(),
                D3D_DRIVER_TYPE_HARDWARE,
                null_mut(),
                0,
                &requested,
                1,
                D3D11_SDK_VERSION,
                &mut device,
                &mut obtained,
                &mut context,
            ));
            try_hr!(d3d_compile(
                VS_SOURCE.as_ptr().cast(),
                VS_SOURCE.len(),
                null(),
                null(),
                null(),
                b"main\0".as_ptr(),
                b"vs_4_0\0".as_ptr(),
                0,
                0,
                &mut vs_blob,
                &mut errors,
            ));
            com_release(&mut errors);
            try_hr!(d3d_compile(
                PS_SOURCE.as_ptr().cast(),
                PS_SOURCE.len(),
                null(),
                null(),
                null(),
                b"main\0".as_ptr(),
                b"ps_4_0\0".as_ptr(),
                0,
                0,
                &mut ps_blob,
                &mut errors,
            ));

            let blob_ptr = |b: *mut c_void| -> (*const c_void, usize) {
                let get_ptr: unsafe extern "system" fn(*mut c_void) -> *const c_void =
                    core::mem::transmute(com_vtbl_slot(b, 3));
                let get_size: unsafe extern "system" fn(*mut c_void) -> usize =
                    core::mem::transmute(com_vtbl_slot(b, 4));
                (get_ptr(b), get_size(b))
            };
            let create_vs: unsafe extern "system" fn(*mut c_void, *const c_void, usize, *mut c_void, *mut *mut c_void) -> HRESULT =
                core::mem::transmute(com_vtbl_slot(device, 12));
            let create_ps: unsafe extern "system" fn(*mut c_void, *const c_void, usize, *mut c_void, *mut *mut c_void) -> HRESULT =
                core::mem::transmute(com_vtbl_slot(device, 15));
            let create_tex: unsafe extern "system" fn(*mut c_void, *const D3D11_TEXTURE2D_DESC, *const c_void, *mut *mut c_void) -> HRESULT =
                core::mem::transmute(com_vtbl_slot(device, 5));
            let create_rtv: unsafe extern "system" fn(*mut c_void, *mut c_void, *const c_void, *mut *mut c_void) -> HRESULT =
                core::mem::transmute(com_vtbl_slot(device, 9));
            let create_rast: unsafe extern "system" fn(*mut c_void, *const D3D11_RASTERIZER_DESC, *mut *mut c_void) -> HRESULT =
                core::mem::transmute(com_vtbl_slot(device, 22));
            let create_buf: unsafe extern "system" fn(*mut c_void, *const D3D11_BUFFER_DESC, *const c_void, *mut *mut c_void) -> HRESULT =
                core::mem::transmute(com_vtbl_slot(device, 3));
            let dev_removed: unsafe extern "system" fn(*mut c_void) -> HRESULT =
                core::mem::transmute(com_vtbl_slot(device, 39));

            let (vp, vsz) = blob_ptr(vs_blob);
            try_hr!(create_vs(device, vp, vsz, null_mut(), &mut vs));
            let (pp, psz) = blob_ptr(ps_blob);
            try_hr!(create_ps(device, pp, psz, null_mut(), &mut ps));

            let mut tex = D3D11_TEXTURE2D_DESC {
                Width: TARGET_SIZE,
                Height: TARGET_SIZE,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            try_hr!(create_tex(device, &tex, null(), &mut target));
            try_hr!(create_rtv(device, target, null(), &mut view));
            tex.Usage = D3D11_USAGE_STAGING;
            tex.BindFlags = 0;
            tex.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
            try_hr!(create_tex(device, &tex, null(), &mut staging));

            let rast_desc = D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_NONE,
                DepthClipEnable: 1,
                ..Default::default()
            };
            try_hr!(create_rast(device, &rast_desc, &mut raster));

            let rs_set_state: unsafe extern "system" fn(*mut c_void, *mut c_void) = core::mem::transmute(com_vtbl_slot(context, 43));
            let rs_set_vp: unsafe extern "system" fn(*mut c_void, u32, *const D3D11_VIEWPORT) = core::mem::transmute(com_vtbl_slot(context, 44));
            let om_set_rt: unsafe extern "system" fn(*mut c_void, u32, *const *mut c_void, *mut c_void) = core::mem::transmute(com_vtbl_slot(context, 33));
            let vs_set: unsafe extern "system" fn(*mut c_void, *mut c_void, *const *mut c_void, u32) = core::mem::transmute(com_vtbl_slot(context, 11));
            let ps_set: unsafe extern "system" fn(*mut c_void, *mut c_void, *const *mut c_void, u32) = core::mem::transmute(com_vtbl_slot(context, 9));
            let ia_set_topo: unsafe extern "system" fn(*mut c_void, u32) = core::mem::transmute(com_vtbl_slot(context, 24));
            let ia_set_ib: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, u32) = core::mem::transmute(com_vtbl_slot(context, 19));
            let clear_rtv: unsafe extern "system" fn(*mut c_void, *mut c_void, *const f32) = core::mem::transmute(com_vtbl_slot(context, 50));
            let map: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, u32, u32, *mut D3D11_MAPPED_SUBRESOURCE) -> HRESULT = core::mem::transmute(com_vtbl_slot(context, 14));
            let unmap: unsafe extern "system" fn(*mut c_void, *mut c_void, u32) = core::mem::transmute(com_vtbl_slot(context, 15));
            let draw_indexed: unsafe extern "system" fn(*mut c_void, u32, u32, i32) = core::mem::transmute(com_vtbl_slot(context, 12));
            let copy_res: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) = core::mem::transmute(com_vtbl_slot(context, 47));
            let flush: unsafe extern "system" fn(*mut c_void) = core::mem::transmute(com_vtbl_slot(context, 111));

            let vp_rect = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: TARGET_SIZE as f32,
                Height: TARGET_SIZE as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            rs_set_state(context, raster);
            rs_set_vp(context, 1, &vp_rect);
            om_set_rt(context, 1, &view, null_mut());
            vs_set(context, vs, null(), 0);
            ps_set(context, ps, null(), 0);
            ia_set_topo(context, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);

            let bdesc = D3D11_BUFFER_DESC {
                ByteWidth: core::mem::size_of_val(&INDICES) as u32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_INDEX_BUFFER,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE,
                MiscFlags: 0,
                StructureByteStride: 0,
            };

            'batches: for _ in 0..BATCH_COUNT {
                clear_rtv(context, view, BLACK.as_ptr());
                for _ in (0..DRAWS_PER_BATCH).step_by(2) {
                    status = create_buf(device, &bdesc, null(), &mut buffer);
                    if status < 0 {
                        step = line!();
                        break 'batches;
                    }
                    ia_set_ib(context, buffer, DXGI_FORMAT_R16_UINT, 0);
                    for _ in 0..2 {
                        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                        status = map(context, buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, &mut mapped);
                        if status < 0 {
                            step = line!();
                            break 'batches;
                        }
                        core::ptr::copy_nonoverlapping(
                            INDICES.as_ptr().cast::<u8>(),
                            mapped.pData.cast::<u8>(),
                            core::mem::size_of_val(&INDICES),
                        );
                        unmap(context, buffer, 0);
                        draw_indexed(context, 3, 0, 0);
                        completed += 1;
                    }
                    ia_set_ib(context, null_mut(), DXGI_FORMAT_R16_UINT, 0);
                    com_release(&mut buffer);
                }
                copy_res(context, staging, target);
                flush(context);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                status = map(context, staging, 0, D3D11_MAP_READ, 0, &mut mapped);
                if status < 0 {
                    step = line!();
                    break 'batches;
                }
                let total_bytes = (mapped.RowPitch as usize) * (TARGET_SIZE as usize);
                let slice = core::slice::from_raw_parts(mapped.pData.cast::<u8>(), total_bytes);
                let ok = verify_green_surface(slice, mapped.RowPitch as usize, TARGET_SIZE as usize);
                unmap(context, staging, 0);
                if !ok {
                    status = E_FAIL;
                    step = line!();
                    break 'batches;
                }
                status = dev_removed(device);
                if status < 0 {
                    step = line!();
                    break 'batches;
                }
            }
            break;
        }

        if !context.is_null() {
            let clear_state: unsafe extern "system" fn(*mut c_void) =
                core::mem::transmute(com_vtbl_slot(context, 110));
            clear_state(context);
        }
        com_release(&mut buffer);
        com_release(&mut raster);
        com_release(&mut vs);
        com_release(&mut ps);
        com_release(&mut vs_blob);
        com_release(&mut ps_blob);
        com_release(&mut errors);
        com_release(&mut view);
        com_release(&mut staging);
        com_release(&mut target);
        com_release(&mut context);
        com_release(&mut device);
        let _ = sys::FreeLibrary(compiler);
        let _ = sys::FreeLibrary(d3d11);
    }

    (status, completed, step)
}

fn main() {
    let (status, completed, step) = run_d3d11_stress();
    let passed = status >= 0;
    println!(
        "{{\"process_bits\":{},\"hardware\":true,\"draws\":{completed},\"batches\":{BATCH_COUNT},\"hresult\":\"0x{:08x}\",\"step\":{step},\"passed\":{passed}}}",
        core::mem::size_of::<usize>() * 8,
        status as u32,
    );
    if !passed {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn green_surface_checker_respects_row_pitch_padding() {
        let pitch = (TARGET_SIZE as usize) * 4 + 16;
        let mut buf = vec![0xaa_u8; pitch * TARGET_SIZE as usize];
        for y in 0..TARGET_SIZE as usize {
            for x in 0..TARGET_SIZE as usize {
                let off = y * pitch + x * 4;
                buf[off..off + 4].copy_from_slice(&GREEN_RGBA);
            }
        }
        assert!(verify_green_surface(&buf, pitch, TARGET_SIZE as usize));
        buf[pitch * 3 + 8] = 1;
        assert!(!verify_green_surface(&buf, pitch, TARGET_SIZE as usize));
    }
}
