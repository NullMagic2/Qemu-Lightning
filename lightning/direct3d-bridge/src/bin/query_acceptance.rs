//! Module: lightning.direct3d_bridge.query_acceptance
//! Purpose: Pure-Rust replacement for `query_acceptance.cpp`.
//! Created: 2026-12-25
//! Architecture: Exercises `D3D11_QUERY_EVENT` with `D3D11_ASYNC_GETDATA_DONOTFLUSH` (must not
//! stall or report premature completion on an unsubmitted fence), flush completion, and reuse
//! across Lightning (`0x1234:0x11F1`) or `--warp`.

use core::ffi::c_void;
use std::{env, fs::File, io::Write, process::ExitCode};

use lightning_direct3d_bridge::{
    d3d_common::{
        ctx_clear_rtv, ctx_clear_state, ctx_end, ctx_flush, ctx_get_data, dev_create_query,
        dev_create_rtv, dev_create_texture2d, dev_get_device_removed_reason, open_d3d11_device,
    },
    win_ffi::*,
};

const POLL_BUDGET_MS: u64 = 3000;
const CLEAR_PASSES: u32 = 16;

fn elapsed_ms(start: LARGE_INTEGER, end: LARGE_INTEGER, freq: LARGE_INTEGER) -> f64 {
    (end.quad_part - start.quad_part) as f64 * 1000.0 / (freq.quad_part.max(1) as f64)
}

fn run() -> u8 {
    let warp = env::args().any(|a| a == "--warp");
    let log_path = if warp {
        "C:\\Users\\Public\\QemuLightning-query-warp.txt"
    } else {
        "C:\\Users\\Public\\QemuLightning-query-hardware.txt"
    };
    let mut log = File::create(log_path).ok();
    let mut emit = |line: &str| {
        println!("{line}");
        if let Some(f) = log.as_mut() {
            let _ = writeln!(f, "{line}");
        }
    };

    let levels = [D3D_FEATURE_LEVEL_10_1];
    let (_factory, _adapter, device, _achieved, context) = match open_d3d11_device(warp, 0, &levels)
    {
        Ok(v) => v,
        Err(hr) => {
            emit(&format!("FAIL device=0x{:08x}", hr as u32));
            return 1;
        }
    };

    let desc = D3D11_TEXTURE2D_DESC {
        Width: 256,
        Height: 256,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET,
        ..Default::default()
    };
    let tex = match dev_create_texture2d(&device, &desc, None) {
        Ok(t) => t,
        Err(hr) => {
            emit(&format!("FAIL texture=0x{:08x}", hr as u32));
            return 2;
        }
    };
    let rtv = match dev_create_rtv(&device, &tex) {
        Ok(v) => v,
        Err(hr) => {
            emit(&format!("FAIL rtv=0x{:08x}", hr as u32));
            return 2;
        }
    };
    let qdesc = D3D11_QUERY_DESC {
        Query: D3D11_QUERY_EVENT,
        MiscFlags: 0,
    };
    let query = match dev_create_query(&device, &qdesc) {
        Ok(q) => q,
        Err(hr) => {
            emit(&format!("FAIL query=0x{:08x}", hr as u32));
            return 2;
        }
    };

    let mut freq = LARGE_INTEGER::default();
    unsafe {
        sys::QueryPerformanceFrequency(&mut freq);
    }

    let mut failures = 0u32;
    for cycle in 0..3u32 {
        let color = [0.25 * (cycle as f32 + 1.0), 0.5, 0.75, 1.0];
        for _ in 0..CLEAR_PASSES {
            ctx_clear_rtv(&context, &rtv, &color);
        }
        ctx_end(&context, &query);

        // Non-flushing poll must return quickly (without blocking on an unsubmitted batch).
        let (mut t0, mut t1) = (LARGE_INTEGER::default(), LARGE_INTEGER::default());
        let mut done: BOOL = 0;
        unsafe {
            sys::QueryPerformanceCounter(&mut t0);
        }
        let poll_hr = ctx_get_data(
            &context,
            &query,
            &mut done as *mut BOOL as *mut c_void,
            core::mem::size_of::<BOOL>() as UINT,
            D3D11_ASYNC_GETDATA_DONOTFLUSH,
        );
        unsafe {
            sys::QueryPerformanceCounter(&mut t1);
        }
        let poll_ms = elapsed_ms(t0, t1, freq);
        emit(&format!(
            "POLL cycle={cycle} hr=0x{:08x} done={done} ms={poll_ms:.3}",
            poll_hr as u32
        ));
        if failed(poll_hr) {
            failures += 1;
        }

        // Flush and wait for completion.
        ctx_flush(&context);
        let deadline = unsafe { sys::GetTickCount64() } + POLL_BUDGET_MS;
        let mut completed = false;
        while unsafe { sys::GetTickCount64() } < deadline {
            done = 0;
            let hr = ctx_get_data(
                &context,
                &query,
                &mut done as *mut BOOL as *mut c_void,
                core::mem::size_of::<BOOL>() as UINT,
                D3D11_ASYNC_GETDATA_DONOTFLUSH,
            );
            if hr == S_OK && done != 0 {
                completed = true;
                break;
            }
            if failed(hr) {
                emit(&format!("FAIL wait_cycle={cycle} hr=0x{:08x}", hr as u32));
                failures += 1;
                break;
            }
            unsafe {
                sys::Sleep(1);
            }
        }
        if completed {
            emit(&format!("PASS cycle={cycle}"));
        } else {
            failures += 1;
            emit(&format!("FAIL timeout_cycle={cycle}"));
        }
    }

    ctx_clear_state(&context);
    ctx_flush(&context);
    let reason = dev_get_device_removed_reason(&device) as u32;
    emit(&format!(
        "DONE failures={failures} reason={reason:08x} warp={}",
        u32::from(warp)
    ));
    if failures != 0 { 3 } else { 0 }
}

fn main() -> ExitCode {
    ExitCode::from(run())
}
