//! Module: lightning.direct3d_bridge.d3d11_shared_lifetime
//! Purpose: Pure-Rust replacement for `lightning/validation/d3d11-shared-lifetime.c`.
//! Created: 2026-12-25
//! Architecture: Verifies an NT shared handle (`SHARED_NTHANDLE | SHARED_KEYEDMUTEX`) retains
//! backing pixels after the producing hardware D3D11 device exits, using shared `d3d_common` helpers.

use core::ffi::c_void;
use std::{env, process::ExitCode};

use lightning_direct3d_bridge::{
    d3d_common::{
        complete_gpu_event, create_hardware_d3d11_device, ctx_clear_state, ctx_flush,
        dev1_open_shared_resource1, dev_create_texture2d, dxgi_resource1_create_shared_handle,
        find_output_arg, generate_shared_pixel_pattern, keyed_mutex_acquire, keyed_mutex_release,
        verify_u32_texture_readback, OutputLog,
    },
    win_ffi::*,
};

fn try_hr(log: &mut OutputLog, label: &str, hr: HRESULT) -> bool {
    log.line(&format!("{label}=0x{:08x}", hr as u32));
    hr == S_OK
}

fn run() -> u8 {
    let args: Vec<String> = env::args().skip(1).collect();
    let open_only = args.iter().any(|a| a == "--open-only");
    let mut log = match OutputLog::open_optional(find_output_arg(&args)) {
        Ok(l) => l,
        Err(_) => return 1,
    };

    let pixels = generate_shared_pixel_pattern(64, 64);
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
        MiscFlags: D3D11_RESOURCE_MISC_SHARED_NTHANDLE | D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr() as *const c_void,
        SysMemPitch: 64 * 4,
        SysMemSlicePitch: 0,
    };

    // Producer scope: dropped completely before consumer opens the NT handle.
    let mut shared: HANDLE = core::ptr::null_mut();
    let producer_ok = (|| -> bool {
        let (device, _lvl, context) = match create_hardware_d3d11_device(0, &[]) {
            Ok(v) => {
                try_hr(&mut log, "producer_device", S_OK);
                v
            }
            Err(hr) => return try_hr(&mut log, "producer_device", hr),
        };
        let image = match dev_create_texture2d(&device, &desc, Some(&init)) {
            Ok(t) => {
                try_hr(&mut log, "shared_texture", S_OK);
                t
            }
            Err(hr) => return try_hr(&mut log, "shared_texture", hr),
        };
        let resource: ComPtr<IDXGIResource1> = match image.query_interface(&IID_IDXGI_RESOURCE1) {
            Ok(r) => {
                try_hr(&mut log, "shared_interface", S_OK);
                r
            }
            Err(hr) => return try_hr(&mut log, "shared_interface", hr),
        };
        shared = match dxgi_resource1_create_shared_handle(
            &resource,
            DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE,
        ) {
            Ok(h) => {
                try_hr(&mut log, "nt_handle", S_OK);
                h
            }
            Err(hr) => return try_hr(&mut log, "nt_handle", hr),
        };
        if open_only {
            if !try_hr(&mut log, "producer_complete", complete_gpu_event(&device, &context, 5000)) {
                return false;
            }
        } else {
            let mutex: ComPtr<IDXGIKeyedMutex> = match image.query_interface(&IID_IDXGI_KEYED_MUTEX)
            {
                Ok(m) => {
                    try_hr(&mut log, "producer_mutex", S_OK);
                    m
                }
                Err(hr) => return try_hr(&mut log, "producer_mutex", hr),
            };
            if !try_hr(&mut log, "producer_acquire", keyed_mutex_acquire(&mutex, 0, 3000))
                || !try_hr(&mut log, "producer_complete", complete_gpu_event(&device, &context, 5000))
            {
                return false;
            }
            match verify_u32_texture_readback(&device, &context, &image, &pixels, 5000) {
                Ok((wrong, first)) => {
                    log.line(&format!(
                        "producer_mismatches={wrong} first=0x{first:08x} expected=0x{:08x}",
                        pixels[0]
                    ));
                    if wrong != 0 {
                        return false;
                    }
                }
                Err((phase, hr)) => return try_hr(&mut log, &format!("producer_{phase}"), hr),
            }
            if !try_hr(&mut log, "producer_release", keyed_mutex_release(&mutex, 1)) {
                return false;
            }
        }
        ctx_clear_state(&context);
        ctx_flush(&context);
        true
    })();

    let mut result = 1u8;
    if producer_ok {
        log.line("producer_released=1");
        result = (|| -> u8 {
            let (device, _lvl, context) = match create_hardware_d3d11_device(0, &[]) {
                Ok(v) => {
                    try_hr(&mut log, "consumer_device", S_OK);
                    v
                }
                Err(hr) => {
                    try_hr(&mut log, "consumer_device", hr);
                    return 1;
                }
            };
            let device1: ComPtr<ID3D11Device1> = match device.query_interface(&IID_ID3D11_DEVICE1) {
                Ok(d) => {
                    try_hr(&mut log, "consumer_interface", S_OK);
                    d
                }
                Err(hr) => {
                    try_hr(&mut log, "consumer_interface", hr);
                    return 1;
                }
            };
            let image: ComPtr<ID3D11Texture2D> =
                match dev1_open_shared_resource1(&device1, shared, &IID_ID3D11_TEXTURE2D) {
                    Ok(t) => {
                        try_hr(&mut log, "open_after_producer_release", S_OK);
                        t
                    }
                    Err(hr) => {
                        try_hr(&mut log, "open_after_producer_release", hr);
                        return 1;
                    }
                };
            if open_only {
                ctx_clear_state(&context);
                ctx_flush(&context);
                return 0;
            }
            let mutex: ComPtr<IDXGIKeyedMutex> = match image.query_interface(&IID_IDXGI_KEYED_MUTEX)
            {
                Ok(m) => {
                    try_hr(&mut log, "consumer_mutex", S_OK);
                    m
                }
                Err(hr) => {
                    try_hr(&mut log, "consumer_mutex", hr);
                    return 1;
                }
            };
            if !try_hr(&mut log, "consumer_acquire", keyed_mutex_acquire(&mutex, 1, 3000)) {
                return 1;
            }
            // Close NT handle now; the imported resource owns storage independently.
            unsafe {
                sys::CloseHandle(shared);
            }
            shared = core::ptr::null_mut();

            let (mismatches, first) =
                match verify_u32_texture_readback(&device, &context, &image, &pixels, 5000) {
                    Ok(v) => v,
                    Err((phase, hr)) => {
                        try_hr(&mut log, phase, hr);
                        return 1;
                    }
                };
            log.line(&format!(
                "consumer_first=0x{first:08x} expected=0x{:08x}",
                pixels[0]
            ));
            if !try_hr(&mut log, "consumer_release", keyed_mutex_release(&mutex, 2)) {
                return 1;
            }
            log.line(&format!("checked_pixels=4096 mismatches={mismatches}"));
            ctx_clear_state(&context);
            ctx_flush(&context);
            if mismatches != 0 { 2 } else { 0 }
        })();
    }

    if !shared.is_null() {
        unsafe {
            sys::CloseHandle(shared);
        }
    }
    log.line(&format!("result={result}"));
    result
}

fn main() -> ExitCode {
    ExitCode::from(run())
}
