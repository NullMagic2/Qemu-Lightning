//! Module: lightning.direct3d_bridge.native_smoke
//! Purpose: Pure-Rust replacement for `native_smoke.cpp` + `vulkan_probe.h` (`LightningD3dBridgeSmoke.exe`).
//! Created: 2026-12-25
//! Architecture: Gates on `vulkan_probe::run_native_vulkan_probe()`, supports `QLG_TEST_PROBE_ONLY=1`,
//! then loads sibling `dxgi.dll` + `d3d11.dll`, creates FL10_0 on the exact paired LUID, renders a
//! 64x64 triangle, reads back via staging texture, and verifies every non-edge pixel analytically.

use core::ffi::c_void;
use core::ptr;
use std::{env, path::PathBuf, process::ExitCode};

use lightning_direct3d_bridge::{
    d3d_common::{
        adapter_get_desc1, bind_triangle_pipeline, ctx_clear_rtv, ctx_clear_state,
        ctx_copy_resource, ctx_draw, ctx_flush, ctx_map, ctx_om_set_render_targets,
        ctx_rs_set_viewport, ctx_unmap, dev_create_rtv, dev_create_texture2d,
        factory_enum_adapters1, get_proc, PfnCreateDxgiFactory1, PfnD3d11CreateDevice,
    },
    pixel_verify::verify_triangle_rgba8,
    vulkan_probe::{
        run_native_vulkan_probe, EXIT_FAILED_OPERATION, EXIT_INVALID_SELECTION,
    },
    win_ffi::*,
};

const IMAGE_WIDTH: u32 = 64;
const IMAGE_HEIGHT: u32 = 64;
const TRIANGLE_HALF_EXTENT: f32 = 0.75;
const CLEAR_COLOR: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const BACKGROUND_COLOR: [u8; 4] = [0, 0, 255, 255];
const DRAW_COLOR: [u8; 4] = [64, 128, 191, 255];

fn check_hr(hr: HRESULT, phase: &str) -> Result<(), (i32, String)> {
    if failed(hr) {
        Err((
            EXIT_FAILED_OPERATION,
            format!("FAIL: {phase} returned HRESULT 0x{:08x}.", hr as u32),
        ))
    } else {
        Ok(())
    }
}

fn run() -> Result<(), (i32, String)> {
    let probe = run_native_vulkan_probe().map_err(|f| (f.exit_code, f.message))?;
    if env::var("QLG_TEST_PROBE_ONLY").ok().as_deref() == Some("1") {
        return Ok(());
    }

    // Bind unmodified Vulkan loader to the explicit private driver manifest for DXVK.
    env::set_var("VK_DRIVER_FILES", &probe.manifest_path);
    env::set_var("VK_ICD_FILENAMES", &probe.manifest_path);

    let exe_dir = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .ok_or_else(|| (EXIT_FAILED_OPERATION, "Failed to resolve executable directory.".to_owned()))?;
    let dxgi_path = exe_dir.join("dxgi.dll");
    let d3d11_path = exe_dir.join("d3d11.dll");

    unsafe {
        let bridge_loader = sys::LoadLibraryExW(
            to_wide(&probe.loader_path).as_ptr(),
            ptr::null_mut(),
            LOAD_WITH_ALTERED_SEARCH_PATH,
        );
        let dxgi = sys::LoadLibraryExW(
            to_wide(&dxgi_path.to_string_lossy()).as_ptr(),
            ptr::null_mut(),
            LOAD_WITH_ALTERED_SEARCH_PATH,
        );
        let d3d11 = sys::LoadLibraryExW(
            to_wide(&d3d11_path.to_string_lossy()).as_ptr(),
            ptr::null_mut(),
            LOAD_WITH_ALTERED_SEARCH_PATH,
        );
        if bridge_loader.is_null() || dxgi.is_null() || d3d11.is_null() {
            if !d3d11.is_null() {
                sys::FreeLibrary(d3d11);
            }
            if !dxgi.is_null() {
                sys::FreeLibrary(dxgi);
            }
            if !bridge_loader.is_null() {
                sys::FreeLibrary(bridge_loader);
            }
            return Err((
                EXIT_FAILED_OPERATION,
                "Could not load sibling dxgi.dll, d3d11.dll, or private Vulkan loader.".to_owned(),
            ));
        }

        let res = (|| -> Result<(), (i32, String)> {
            let create_factory: PfnCreateDxgiFactory1 = get_proc(dxgi, "CreateDXGIFactory1")
                .ok_or_else(|| (EXIT_FAILED_OPERATION, "dxgi.dll lacks CreateDXGIFactory1.".to_owned()))?;
            let create_device: PfnD3d11CreateDevice = get_proc(d3d11, "D3D11CreateDevice")
                .ok_or_else(|| (EXIT_FAILED_OPERATION, "d3d11.dll lacks D3D11CreateDevice.".to_owned()))?;

            let mut factory_raw: *mut c_void = ptr::null_mut();
            check_hr(
                create_factory(&IID_IDXGI_FACTORY1, &mut factory_raw),
                "CreateDXGIFactory1",
            )?;
            let factory = ComPtr::from_raw(factory_raw as *mut IDXGIFactory1);

            let mut selected: Option<ComPtr<IDXGIAdapter1>> = None;
            for idx in 0u32.. {
                match factory_enum_adapters1(&factory, idx) {
                    Ok(candidate) => {
                        let desc = adapter_get_desc1(&candidate)
                            .map_err(|hr| (EXIT_FAILED_OPERATION, format!("GetDesc1 failed: 0x{:08x}", hr as u32)))?;
                        if desc.AdapterLuid == probe.luid {
                            if desc.VendorId != probe.vendor_id
                                || desc.DeviceId != probe.device_id
                                || (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE) != 0
                            {
                                return Err((
                                    EXIT_INVALID_SELECTION,
                                    "Selected LUID does not identify the paired Lightning PCI hardware adapter."
                                        .to_owned(),
                                ));
                            }
                            selected = Some(candidate);
                            break;
                        }
                    }
                    Err(hr) if hr == DXGI_ERROR_NOT_FOUND => break,
                    Err(hr) => check_hr(hr, "EnumAdapters1")?,
                }
            }
            let adapter = selected.ok_or_else(|| {
                (
                    EXIT_INVALID_SELECTION,
                    "Selected adapter LUID is not present; no fallback was attempted.".to_owned(),
                )
            })?;

            let requested = D3D_FEATURE_LEVEL_10_0;
            let mut actual = 0u32;
            let mut dev_raw = ptr::null_mut();
            let mut ctx_raw = ptr::null_mut();
            check_hr(
                create_device(
                    adapter.as_ptr(),
                    D3D_DRIVER_TYPE_UNKNOWN,
                    ptr::null_mut(),
                    D3D11_CREATE_DEVICE_SINGLETHREADED,
                    &requested,
                    1,
                    D3D11_SDK_VERSION,
                    &mut dev_raw,
                    &mut actual,
                    &mut ctx_raw,
                ),
                "D3D11CreateDevice(selected adapter, FL10_0)",
            )?;
            if actual != requested {
                return Err((
                    EXIT_FAILED_OPERATION,
                    "FAIL: unexpected Direct3D feature level.".to_owned(),
                ));
            }
            let device = ComPtr::from_raw(dev_raw);
            let context = ComPtr::from_raw(ctx_raw);

            let mut desc = D3D11_TEXTURE2D_DESC {
                Width: IMAGE_WIDTH,
                Height: IMAGE_HEIGHT,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let target = dev_create_texture2d(&device, &desc, None)
                .map_err(|hr| (EXIT_FAILED_OPERATION, format!("CreateTexture2D(default): 0x{:08x}", hr as u32)))?;
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
            let staging = dev_create_texture2d(&device, &desc, None)
                .map_err(|hr| (EXIT_FAILED_OPERATION, format!("CreateTexture2D(staging): 0x{:08x}", hr as u32)))?;
            let view = dev_create_rtv(&device, &target)
                .map_err(|hr| (EXIT_FAILED_OPERATION, format!("CreateRenderTargetView: 0x{:08x}", hr as u32)))?;

            bind_triangle_pipeline(&device, &context, TRIANGLE_HALF_EXTENT, DRAW_COLOR)
                .map_err(|(phase, hr)| (EXIT_FAILED_OPERATION, format!("{phase}: 0x{:08x}", hr as u32)))?;

            let viewport = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: IMAGE_WIDTH as f32,
                Height: IMAGE_HEIGHT as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            ctx_om_set_render_targets(&context, Some(&view));
            ctx_rs_set_viewport(&context, &viewport);
            ctx_clear_rtv(&context, &view, &CLEAR_COLOR);
            ctx_draw(&context, 3, 0);
            ctx_copy_resource(
                &context,
                staging.as_ptr() as *mut c_void,
                target.as_ptr() as *mut c_void,
            );
            let mapped = ctx_map(
                &context,
                staging.as_ptr() as *mut c_void,
                0,
                D3D11_MAP_READ,
                0,
            )
            .map_err(|hr| (EXIT_FAILED_OPERATION, format!("Map(staging): 0x{:08x}", hr as u32)))?;

            let row_pitch = mapped.RowPitch as usize;
            if mapped.pData.is_null() || row_pitch < (IMAGE_WIDTH as usize) * 4 {
                ctx_unmap(&context, staging.as_ptr() as *mut c_void, 0);
                return Err((EXIT_FAILED_OPERATION, "Map(staging) layout invalid.".to_owned()));
            }
            let slice = core::slice::from_raw_parts(
                mapped.pData as *const u8,
                row_pitch * (IMAGE_HEIGHT as usize),
            );
            let verified = verify_triangle_rgba8(
                slice,
                row_pitch,
                IMAGE_WIDTH,
                IMAGE_HEIGHT,
                TRIANGLE_HALF_EXTENT,
                DRAW_COLOR,
                BACKGROUND_COLOR,
            );
            ctx_unmap(&context, staging.as_ptr() as *mut c_void, 0);
            ctx_clear_state(&context);
            ctx_flush(&context);

            match verified {
                Ok(n) if n > 0 => {
                    println!(
                        "PASS: native guest Vulkan-backed public D3D11CreateDevice, texture/RTV/shader/state creation, Draw, CopyResource and Map on the explicitly selected adapter."
                    );
                    Ok(())
                }
                _ => Err((
                    EXIT_FAILED_OPERATION,
                    "FAIL: selected bridge GPU returned incorrect shader/background pixels."
                        .to_owned(),
                )),
            }
        })();

        sys::FreeLibrary(d3d11);
        sys::FreeLibrary(dxgi);
        sys::FreeLibrary(bridge_loader);
        res
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err((code, msg)) => {
            eprintln!("{msg}");
            ExitCode::from(code.clamp(1, 255) as u8)
        }
    }
}
