//! Module: lightning.direct3d_bridge.d3d11_health
//! Purpose: Pure-Rust replacement for `lightning/validation/d3d11-health.c`.
//! Created: 2026-12-25
//! Architecture: Forces a hardware-only D3D11 device (no WARP fallback), reports adapter
//! identity, optionally tests `--video-rejection`, and verifies 60 clear + staging readback frames.

use core::ffi::c_void;
use std::{env, process::ExitCode};

use lightning_direct3d_bridge::{
    d3d_common::{
        create_hardware_d3d11_device, ctx_clear_rtv, ctx_clear_state, ctx_copy_resource,
        ctx_flush, ctx_map, ctx_unmap, dev_create_rtv, dev_create_texture2d,
        dev_get_device_removed_reason, dxgi_adapter_get_desc, dxgi_device_get_adapter,
    },
    win_ffi::*,
};

fn run() -> u8 {
    let video_rejection = env::args().any(|a| a == "--video-rejection");
    let levels = [
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_10_0,
    ];
    let (device, level, context) = match create_hardware_d3d11_device(0, &levels) {
        Ok(v) => v,
        Err(hr) => {
            println!("hardware_device_failed=0x{:08x}", hr as u32);
            return 1;
        }
    };
    let dxgi: ComPtr<IDXGIDevice> = match device.query_interface(&IID_IDXGI_DEVICE) {
        Ok(d) => d,
        Err(_) => return 2,
    };
    let adapter = match dxgi_device_get_adapter(&dxgi) {
        Ok(a) => a,
        Err(_) => return 3,
    };
    let desc = match dxgi_adapter_get_desc(&adapter) {
        Ok(d) => d,
        Err(_) => return 4,
    };
    println!(
        "adapter={}\nvendor_id=0x{:x}\ndevice_id=0x{:x}\nfeature_level=0x{:x}\ndedicated_video_bytes={}",
        from_wide_nul(&desc.Description),
        desc.VendorId,
        desc.DeviceId,
        level,
        desc.DedicatedVideoMemory
    );

    if video_rejection {
        println!(
            "primary_before_video=0x{:08x}",
            dev_get_device_removed_reason(&device) as u32
        );
        let video_hr = match create_hardware_d3d11_device(D3D11_CREATE_DEVICE_VIDEO_SUPPORT, &levels)
        {
            Ok(_) => S_OK,
            Err(hr) => hr,
        };
        println!("secondary_video_result=0x{:08x}", video_hr as u32);
        println!(
            "primary_after_video=0x{:08x}",
            dev_get_device_removed_reason(&device) as u32
        );
    }

    let mut tex_desc = D3D11_TEXTURE2D_DESC {
        Width: 64,
        Height: 64,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET,
        ..Default::default()
    };
    let target = match dev_create_texture2d(&device, &tex_desc, None) {
        Ok(t) => t,
        Err(_) => return 5,
    };
    let view = match dev_create_rtv(&device, &target) {
        Ok(v) => v,
        Err(_) => return 6,
    };
    tex_desc.Usage = D3D11_USAGE_STAGING;
    tex_desc.BindFlags = 0;
    tex_desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    let readback = match dev_create_texture2d(&device, &tex_desc, None) {
        Ok(t) => t,
        Err(_) => return 7,
    };

    let color = [0.2f32, 0.4, 0.6, 1.0];
    for _ in 0..60u32 {
        ctx_clear_rtv(&context, &view, &color);
        ctx_copy_resource(
            &context,
            readback.as_ptr() as *mut c_void,
            target.as_ptr() as *mut c_void,
        );
        let map = match ctx_map(
            &context,
            readback.as_ptr() as *mut c_void,
            0,
            D3D11_MAP_READ,
            0,
        ) {
            Ok(m) => m,
            Err(hr) => {
                println!("map_failed=0x{:08x}", hr as u32);
                return 8;
            }
        };
        let mut errors = 0u32;
        let pitch = map.RowPitch as usize;
        if map.pData.is_null() || pitch < 64 * 4 {
            ctx_unmap(&context, readback.as_ptr() as *mut c_void, 0);
            return 9;
        }
        let bytes = unsafe { core::slice::from_raw_parts(map.pData as *const u8, pitch * 64) };
        for y in 0..64usize {
            let row = &bytes[y * pitch..];
            for x in 0..64usize {
                if row[x * 4..x * 4 + 4] != [51, 102, 153, 255] {
                    errors += 1;
                }
            }
        }
        ctx_unmap(&context, readback.as_ptr() as *mut c_void, 0);
        if errors != 0 {
            println!("pixel_errors={errors}");
            return 9;
        }
    }

    println!("hardware_readback_frames=60\nverified_pixels=245760");
    ctx_clear_state(&context);
    ctx_flush(&context);
    0
}

fn main() -> ExitCode {
    ExitCode::from(run())
}
