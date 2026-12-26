//! Module: lightning.direct3d_bridge.buffer_map_acceptance
//! Purpose: Pure-Rust replacement for `buffer_map_acceptance.cpp`.
//! Created: 2026-12-25
//! Architecture: Exercises dynamic, staging, and constant buffer Map/Unmap/CopyResource
//! combinations on Lightning (`0x1234:0x11F1`) or `--warp` and compares readback bytes.

use core::ffi::c_void;
use std::{env, fs::File, io::Write, process::ExitCode};

use lightning_direct3d_bridge::{
    d3d_common::{
        ctx_clear_state, ctx_copy_resource, ctx_flush, ctx_map, ctx_unmap, dev_create_buffer,
        dev_get_device_removed_reason, open_d3d11_device,
    },
    win_ffi::*,
};

const BUFFER_BYTES: u32 = 256;
const SENTINEL_PATTERN: u8 = 0xA5;

fn run() -> u8 {
    let warp = env::args().any(|a| a == "--warp");
    let log_path = if warp {
        "C:\\Users\\Public\\QemuLightning-bufmap-warp.txt"
    } else {
        "C:\\Users\\Public\\QemuLightning-bufmap-hardware.txt"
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

    let mut failures = 0u32;
    let cases: &[(&str, u32, u32, u32, u32)] = &[
        (
            "dynamic_vertex_discard",
            D3D11_USAGE_DYNAMIC,
            D3D11_BIND_VERTEX_BUFFER,
            D3D11_CPU_ACCESS_WRITE,
            D3D11_MAP_WRITE_DISCARD,
        ),
        (
            "dynamic_vertex_no_overwrite",
            D3D11_USAGE_DYNAMIC,
            D3D11_BIND_VERTEX_BUFFER,
            D3D11_CPU_ACCESS_WRITE,
            D3D11_MAP_WRITE_NO_OVERWRITE,
        ),
        (
            "dynamic_constant_discard",
            D3D11_USAGE_DYNAMIC,
            D3D11_BIND_CONSTANT_BUFFER,
            D3D11_CPU_ACCESS_WRITE,
            D3D11_MAP_WRITE_DISCARD,
        ),
        (
            "staging_read_write",
            D3D11_USAGE_STAGING,
            0,
            D3D11_CPU_ACCESS_READ | D3D11_CPU_ACCESS_WRITE,
            D3D11_MAP_READ_WRITE,
        ),
    ];

    let staging_desc = D3D11_BUFFER_DESC {
        ByteWidth: BUFFER_BYTES,
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ,
        ..Default::default()
    };
    let readback = match dev_create_buffer(&device, &staging_desc, None) {
        Ok(b) => b,
        Err(hr) => {
            emit(&format!("FAIL readback_buffer=0x{:08x}", hr as u32));
            return 2;
        }
    };

    for &(name, usage, bind, access, map_mode) in cases {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: BUFFER_BYTES,
            Usage: usage,
            BindFlags: bind,
            CPUAccessFlags: access,
            ..Default::default()
        };
        let buf = match dev_create_buffer(&device, &desc, None) {
            Ok(b) => b,
            Err(hr) => {
                failures += 1;
                emit(&format!("FAIL {name}_create=0x{:08x}", hr as u32));
                continue;
            }
        };
        match ctx_map(&context, buf.as_ptr() as *mut c_void, 0, map_mode, 0) {
            Ok(mapped) if !mapped.pData.is_null() => {
                let dst = unsafe {
                    core::slice::from_raw_parts_mut(mapped.pData as *mut u8, BUFFER_BYTES as usize)
                };
                dst.fill(SENTINEL_PATTERN);
                ctx_unmap(&context, buf.as_ptr() as *mut c_void, 0);
            }
            Ok(_) => {
                failures += 1;
                emit(&format!("FAIL {name}_null_ptr"));
                continue;
            }
            Err(hr) => {
                failures += 1;
                emit(&format!("FAIL {name}_map=0x{:08x}", hr as u32));
                continue;
            }
        }
        ctx_copy_resource(
            &context,
            readback.as_ptr() as *mut c_void,
            buf.as_ptr() as *mut c_void,
        );
        match ctx_map(&context, readback.as_ptr() as *mut c_void, 0, D3D11_MAP_READ, 0) {
            Ok(mapped) if !mapped.pData.is_null() => {
                let src = unsafe {
                    core::slice::from_raw_parts(mapped.pData as *const u8, BUFFER_BYTES as usize)
                };
                let ok = src.iter().all(|&b| b == SENTINEL_PATTERN);
                ctx_unmap(&context, readback.as_ptr() as *mut c_void, 0);
                if ok {
                    emit(&format!("PASS {name}"));
                } else {
                    failures += 1;
                    emit(&format!("FAIL {name}_verify"));
                }
            }
            Ok(_) => {
                failures += 1;
                emit(&format!("FAIL {name}_readback_null"));
            }
            Err(hr) => {
                failures += 1;
                emit(&format!("FAIL {name}_readback=0x{:08x}", hr as u32));
            }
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
