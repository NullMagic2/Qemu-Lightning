//! Module: lightning.direct3d_bridge.d3d11_shared_pixels
//! Purpose: Pure-Rust replacement for `lightning/validation/d3d11-shared-pixels.c`.
//! Created: 2026-12-25
//! Architecture: Opens a legacy `D3D11_RESOURCE_MISC_SHARED` handle on a second hardware device
//! before releasing the producer, verifying pixel contents on both devices via `d3d_common`.

use core::ffi::c_void;
use std::{env, process::ExitCode};

use lightning_direct3d_bridge::{
    d3d_common::{
        create_hardware_d3d11_device, ctx_clear_state, ctx_flush, dev_create_texture2d,
        dev_open_shared_resource, dxgi_resource_get_shared_handle, find_output_arg,
        generate_shared_pixel_pattern, verify_u32_texture_readback, OutputLog,
    },
    win_ffi::*,
};

fn try_hr(log: &mut OutputLog, label: &str, hr: HRESULT) -> bool {
    log.line(&format!("{label}=0x{:08x}", hr as u32));
    hr == S_OK
}

fn run() -> u8 {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut log = match OutputLog::open_optional(find_output_arg(&args)) {
        Ok(l) => l,
        Err(_) => return 1,
    };
    let pixels = generate_shared_pixel_pattern(64, 64);

    let result = (|| -> u8 {
        let (a, _alvl, ac) = match create_hardware_d3d11_device(0, &[]) {
            Ok(v) => {
                try_hr(&mut log, "producer_device", S_OK);
                v
            }
            Err(hr) => {
                try_hr(&mut log, "producer_device", hr);
                return 1;
            }
        };
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 64,
            Height: 64,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET,
            CPUAccessFlags: 0,
            MiscFlags: D3D11_RESOURCE_MISC_SHARED,
        };
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr() as *const c_void,
            SysMemPitch: 64 * 4,
            SysMemSlicePitch: 0,
        };
        let ai = match dev_create_texture2d(&a, &desc, Some(&init)) {
            Ok(t) => {
                try_hr(&mut log, "producer_texture", S_OK);
                t
            }
            Err(hr) => {
                try_hr(&mut log, "producer_texture", hr);
                return 1;
            }
        };
        match verify_u32_texture_readback(&a, &ac, &ai, &pixels, 5000) {
            Ok((wrong, first)) => {
                log.line(&format!(
                    "producer_mismatches={wrong} first=0x{first:08x} expected=0x{:08x}",
                    pixels[0]
                ));
                if wrong != 0 {
                    return 1;
                }
            }
            Err(_) => return 1,
        }
        let resource: ComPtr<IDXGIResource> = match ai.query_interface(&IID_IDXGI_RESOURCE) {
            Ok(r) => {
                try_hr(&mut log, "resource_interface", S_OK);
                r
            }
            Err(hr) => {
                try_hr(&mut log, "resource_interface", hr);
                return 1;
            }
        };
        let shared = match dxgi_resource_get_shared_handle(&resource) {
            Ok(h) => {
                try_hr(&mut log, "shared_handle", S_OK);
                h
            }
            Err(hr) => {
                try_hr(&mut log, "shared_handle", hr);
                return 1;
            }
        };
        let (b, _blvl, bc) = match create_hardware_d3d11_device(0, &[]) {
            Ok(v) => {
                try_hr(&mut log, "consumer_device", S_OK);
                v
            }
            Err(hr) => {
                try_hr(&mut log, "consumer_device", hr);
                return 1;
            }
        };
        let bi: ComPtr<ID3D11Texture2D> =
            match dev_open_shared_resource(&b, shared, &IID_ID3D11_TEXTURE2D) {
                Ok(t) => {
                    try_hr(&mut log, "consumer_open", S_OK);
                    t
                }
                Err(hr) => {
                    try_hr(&mut log, "consumer_open", hr);
                    return 1;
                }
            };
        // Release producer completely before reading on consumer.
        drop(resource);
        drop(ai);
        ctx_clear_state(&ac);
        ctx_flush(&ac);
        drop(ac);
        drop(a);
        log.line("producer_released=1");

        let code = match verify_u32_texture_readback(&b, &bc, &bi, &pixels, 5000) {
            Ok((wrong, first)) => {
                log.line(&format!(
                    "consumer_mismatches={wrong} first=0x{first:08x} expected=0x{:08x}",
                    pixels[0]
                ));
                if wrong != 0 { 2 } else { 0 }
            }
            Err(_) => 2,
        };
        ctx_clear_state(&bc);
        ctx_flush(&bc);
        code
    })();

    log.line(&format!("result={result}"));
    result
}

fn main() -> ExitCode {
    ExitCode::from(run())
}
