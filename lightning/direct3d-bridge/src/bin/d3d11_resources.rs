//! Module: lightning.direct3d_bridge.d3d11_resources
//! Purpose: Pure-Rust replacement for `lightning/validation/d3d11-resources.c`.
//! Created: 2026-12-25
//! Architecture: Hardware-only mip upload/readback conformance across RGBA8/A8/R8/BGRA8,
//! 640 MiB concurrent aperture mapping pressure (160 x 4 MiB retained mappings), and
//! self-debugging child capture for `OutputDebugString` diagnostics.

use core::ffi::c_void;
use core::ptr;
use std::{env, process::ExitCode};

use lightning_direct3d_bridge::{
    d3d_common::{
        create_hardware_d3d11_device, ctx_clear_state, ctx_copy_resource, ctx_flush, ctx_map,
        ctx_unmap, dev_create_texture2d, dev_get_device_removed_reason,
    },
    win_ffi::*,
};

fn exercise(
    dev: &ComPtr<ID3D11Device>,
    ctx: &ComPtr<ID3D11DeviceContext>,
    format: u32,
    bytes: usize,
    width: u32,
    height: u32,
    levels: u32,
    iteration: u32,
) -> Result<(), ()> {
    let mut desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: levels,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE | D3D11_CPU_ACCESS_READ,
        MiscFlags: 0,
    };
    let report_fail = |op: &str, hr: HRESULT| {
        println!(
            "failure operation={op} hr=0x{:08x} removed=0x{:08x} format={format} size={width}x{height} levels={levels} iteration={iteration}",
            hr as u32,
            dev_get_device_removed_reason(dev) as u32
        );
    };
    let staging = dev_create_texture2d(dev, &desc, None).map_err(|hr| report_fail("create-staging", hr))?;
    desc.Usage = D3D11_USAGE_DEFAULT;
    desc.CPUAccessFlags = 0;
    desc.BindFlags = D3D11_BIND_SHADER_RESOURCE;
    let gpu = dev_create_texture2d(dev, &desc, None).map_err(|hr| report_fail("create-gpu", hr))?;

    for level in 0..levels {
        let w = (width >> level).max(1) as usize;
        let h = (height >> level).max(1) as usize;
        let map = ctx_map(ctx, staging.as_ptr() as *mut c_void, level, D3D11_MAP_WRITE, 0)
            .map_err(|hr| report_fail("map-write", hr))?;
        let pitch = map.RowPitch as usize;
        for y in 0..h {
            let val = ((iteration + level + y as u32) % 251) as u8;
            unsafe {
                ptr::write_bytes((map.pData as *mut u8).add(y * pitch), val, w * bytes);
            }
        }
        ctx_unmap(ctx, staging.as_ptr() as *mut c_void, level);
    }

    ctx_copy_resource(ctx, gpu.as_ptr() as *mut c_void, staging.as_ptr() as *mut c_void);
    ctx_copy_resource(ctx, staging.as_ptr() as *mut c_void, gpu.as_ptr() as *mut c_void);

    for level in 0..levels {
        let w = (width >> level).max(1) as usize;
        let h = (height >> level).max(1) as usize;
        let map = ctx_map(ctx, staging.as_ptr() as *mut c_void, level, D3D11_MAP_READ, 0)
            .map_err(|hr| report_fail("map-read", hr))?;
        let pitch = map.RowPitch as usize;
        for y in 0..h {
            let expected = ((iteration + level + y as u32) % 251) as u8;
            let row = unsafe {
                core::slice::from_raw_parts((map.pData as *const u8).add(y * pitch), w * bytes)
            };
            for (x, &actual) in row.iter().enumerate() {
                if actual != expected {
                    println!(
                        "pixel-mismatch format={format} size={width}x{height} level={level} x={x} y={y} actual={actual} expected={expected}"
                    );
                    ctx_unmap(ctx, staging.as_ptr() as *mut c_void, level);
                    report_fail("verify", E_FAIL);
                    return Err(());
                }
            }
        }
        ctx_unmap(ctx, staging.as_ptr() as *mut c_void, level);
    }
    Ok(())
}

fn mapping_pressure(dev: &ComPtr<ID3D11Device>, ctx: &ComPtr<ID3D11DeviceContext>) -> bool {
    const COUNT: usize = 160;
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 1024,
        Height: 1024,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ | D3D11_CPU_ACCESS_WRITE,
        MiscFlags: 0,
    };
    let mut textures: Vec<ComPtr<ID3D11Texture2D>> = Vec::with_capacity(COUNT);
    let mut maps: Vec<D3D11_MAPPED_SUBRESOURCE> = Vec::with_capacity(COUNT);
    let mut result = S_OK;

    for i in 0..COUNT {
        let tex = match dev_create_texture2d(dev, &desc, None) {
            Ok(t) => t,
            Err(hr) => {
                result = hr;
                break;
            }
        };
        let mapped = match ctx_map(ctx, tex.as_ptr() as *mut c_void, 0, D3D11_MAP_READ_WRITE, 0) {
            Ok(m) => m,
            Err(hr) => {
                result = hr;
                textures.push(tex);
                break;
            }
        };
        for y in 0..desc.Height as usize {
            unsafe {
                let row = (mapped.pData as *mut u8).add(y * mapped.RowPitch as usize);
                *row = (i + y) as u8;
                *row.add(4095) = (i ^ y) as u8;
            }
        }
        textures.push(tex);
        maps.push(mapped);
    }

    for (i, mapped) in maps.iter().enumerate() {
        for y in 0..desc.Height as usize {
            unsafe {
                let row = (mapped.pData as *const u8).add(y * mapped.RowPitch as usize);
                if *row != (i + y) as u8 || *row.add(4095) != (i ^ y) as u8 {
                    result = E_FAIL;
                }
            }
        }
    }

    let mapped_count = maps.len();
    println!(
        "concurrent_mappings={mapped_count} retained_bytes={} result=0x{:08x} removed=0x{:08x}",
        (mapped_count as u64) * (desc.Width as u64) * (desc.Height as u64) * 4,
        result as u32,
        dev_get_device_removed_reason(dev) as u32
    );
    for tex in textures.iter().take(mapped_count) {
        ctx_unmap(ctx, tex.as_ptr() as *mut c_void, 0);
    }
    failed(result) || mapped_count != COUNT
}

fn debug_child() -> u8 {
    unsafe {
        let mut exe_buf = [0u16; 260];
        let len = sys::GetModuleFileNameW(ptr::null_mut(), exe_buf.as_mut_ptr(), exe_buf.len() as DWORD);
        if len == 0 {
            return 10;
        }
        let exe = from_wide_nul(&exe_buf[..len as usize]);
        let exe_w = to_wide(&exe);
        let mut cmd_w = to_wide(&format!("\"{exe}\" --child"));
        let mut startup = STARTUPINFOW::default();
        let mut child = PROCESS_INFORMATION::default();
        if sys::CreateProcessW(
            exe_w.as_ptr(),
            cmd_w.as_mut_ptr(),
            ptr::null_mut(),
            ptr::null_mut(),
            1,
            DEBUG_ONLY_THIS_PROCESS,
            ptr::null_mut(),
            ptr::null(),
            &mut startup,
            &mut child,
        ) == 0
        {
            return 11;
        }
        sys::CloseHandle(child.hThread);

        loop {
            let mut event = DEBUG_EVENT::default();
            if sys::WaitForDebugEvent(&mut event, INFINITE) == 0 {
                sys::CloseHandle(child.hProcess);
                return 12;
            }
            let mut disposition = DBG_CONTINUE;
            match event.dwDebugEventCode {
                CREATE_PROCESS_DEBUG_EVENT => {
                    let info = ptr::read_unaligned(
                        event.payload.as_ptr() as *const CREATE_PROCESS_DEBUG_INFO_HEAD
                    );
                    if !info.hFile.is_null() {
                        sys::CloseHandle(info.hFile);
                    }
                    sys::CloseHandle(info.hThread);
                    sys::CloseHandle(info.hProcess);
                }
                CREATE_THREAD_DEBUG_EVENT => {
                    let info = ptr::read_unaligned(
                        event.payload.as_ptr() as *const CREATE_THREAD_DEBUG_INFO_HEAD
                    );
                    sys::CloseHandle(info.hThread);
                }
                LOAD_DLL_DEBUG_EVENT => {
                    let info = ptr::read_unaligned(
                        event.payload.as_ptr() as *const LOAD_DLL_DEBUG_INFO_HEAD
                    );
                    if !info.hFile.is_null() {
                        sys::CloseHandle(info.hFile);
                    }
                }
                OUTPUT_DEBUG_STRING_EVENT => {
                    let info = ptr::read_unaligned(
                        event.payload.as_ptr() as *const OUTPUT_DEBUG_STRING_INFO
                    );
                    let mut buf = [0u8; 4096];
                    let elem = if info.fUnicode != 0 { 2usize } else { 1usize };
                    let want = (info.nDebugStringLength as usize * elem).min(buf.len() - 2);
                    let mut got = 0usize;
                    if sys::ReadProcessMemory(
                        child.hProcess,
                        info.lpDebugStringData,
                        buf.as_mut_ptr() as *mut c_void,
                        want,
                        &mut got,
                    ) != 0
                    {
                        if info.fUnicode != 0 {
                            let words: Vec<u16> = buf[..got]
                                .chunks_exact(2)
                                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                                .collect();
                            print!("driver: {}", from_wide_nul(&words));
                        } else {
                            let nul = buf[..got].iter().position(|&b| b == 0).unwrap_or(got);
                            print!("driver: {}", String::from_utf8_lossy(&buf[..nul]));
                        }
                    }
                }
                EXCEPTION_DEBUG_EVENT => {
                    let code = u32::from_le_bytes([
                        event.payload[0],
                        event.payload[1],
                        event.payload[2],
                        event.payload[3],
                    ]);
                    if code != EXCEPTION_BREAKPOINT {
                        disposition = DBG_EXCEPTION_NOT_HANDLED;
                    }
                }
                EXIT_PROCESS_DEBUG_EVENT => {
                    let code = u32::from_le_bytes([
                        event.payload[0],
                        event.payload[1],
                        event.payload[2],
                        event.payload[3],
                    ]);
                    sys::ContinueDebugEvent(event.dwProcessId, event.dwThreadId, disposition);
                    sys::CloseHandle(child.hProcess);
                    return code.min(255) as u8;
                }
                _ => {}
            }
            sys::ContinueDebugEvent(event.dwProcessId, event.dwThreadId, disposition);
        }
    }
}

fn run() -> u8 {
    if env::args().len() == 1 {
        return debug_child();
    }
    let (device, level, context) = match create_hardware_d3d11_device(0, &[]) {
        Ok(v) => v,
        Err(hr) => {
            println!("device-failed=0x{:08x}", hr as u32);
            return 1;
        }
    };
    let formats = [
        (DXGI_FORMAT_R8G8B8A8_UNORM, 4usize),
        (DXGI_FORMAT_A8_UNORM, 1usize),
        (DXGI_FORMAT_R8_UNORM, 1usize),
        (DXGI_FORMAT_B8G8R8A8_UNORM, 4usize),
    ];
    let mut checks = 0u32;
    for &(format, bytes) in &formats {
        for repeat in 0..80u32 {
            if exercise(&device, &context, format, bytes, 1024, 512, 11, repeat).is_err() {
                return 2;
            }
            checks += 1;
        }
        println!("format={format} mip-upload-readbacks=80");
    }
    println!(
        "resource_checks={checks} feature_level=0x{:x} removed=0x{:08x}",
        level,
        dev_get_device_removed_reason(&device) as u32
    );
    if mapping_pressure(&device, &context) {
        return 3;
    }
    ctx_clear_state(&context);
    ctx_flush(&context);
    0
}

fn main() -> ExitCode {
    ExitCode::from(run())
}
