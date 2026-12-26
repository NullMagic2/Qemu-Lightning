//! Module: lightning.direct3d_bridge.dxgi_frame_latency
//! Purpose: Pure-Rust replacement for `lightning/validation/dxgi-frame-latency.c`.
//! Created: 2026-12-25
//! Architecture: Exercises DXGI waitable flip (`--waitable`), flip sequential (`--flip`),
//! and legacy blt swapchains on a hardware-only D3D11 device with bounded message-pumping waits.

use core::ptr;
use std::{env, process::ExitCode};

use lightning_direct3d_bridge::{
    d3d_common::{
        create_hardware_d3d11_device, ctx_clear_rtv, ctx_clear_state, ctx_flush, dev_create_rtv,
        dev_get_device_removed_reason, dxgi_device_get_adapter, dxgi_object_get_parent,
        factory2_create_swap_chain_for_hwnd, find_output_arg, pump_messages,
        swap_chain1_get_buffer, swap_chain1_present, swap_chain2_get_waitable_object,
        swap_chain2_set_max_latency, OutputLog,
    },
    win_ffi::*,
};

fn wait_frame(ready: HANDLE) -> DWORD {
    unsafe {
        let end = sys::GetTickCount64() + 3000;
        loop {
            let now = sys::GetTickCount64();
            if now >= end {
                return WAIT_TIMEOUT;
            }
            let status =
                sys::MsgWaitForMultipleObjects(1, &ready, 0, (end - now) as DWORD, QS_ALLINPUT);
            if status != WAIT_OBJECT_0 + 1 {
                return status;
            }
            pump_messages();
        }
    }
}

fn run() -> u8 {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut log = match OutputLog::open_optional(find_output_arg(&args)) {
        Ok(l) => l,
        Err(_) => return 14,
    };
    let waitable = args.iter().any(|a| a == "--waitable");
    let flip = waitable || args.iter().any(|a| a == "--flip");

    let class_name = to_wide("LightningPresentationValidation");
    let title = to_wide("Lightning presentation validation");
    let window = unsafe {
        let hinst = sys::GetModuleHandleW(ptr::null());
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: sys::DefWindowProcW,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: ptr::null_mut(),
            hCursor: ptr::null_mut(),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        if sys::RegisterClassW(&wc) == 0 {
            return 1;
        }
        let hwnd = sys::CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            360,
            280,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ptr::null_mut(),
        );
        if hwnd.is_null() {
            return 2;
        }
        sys::ShowWindow(hwnd, SW_SHOWNORMAL);
        hwnd
    };

    let (device, level, context) = match create_hardware_d3d11_device(0, &[]) {
        Ok(v) => {
            log.line(&format!("device=0x00000000 feature_level=0x{:x}", v.1));
            v
        }
        Err(hr) => {
            log.line(&format!("device=0x{:08x} feature_level=0x0", hr as u32));
            unsafe { sys::DestroyWindow(window) };
            return 3;
        }
    };
    let _ = level;
    let dxgi: ComPtr<IDXGIDevice> = match device.query_interface(&IID_IDXGI_DEVICE) {
        Ok(d) => d,
        Err(_) => {
            unsafe { sys::DestroyWindow(window) };
            return 4;
        }
    };
    let adapter = match dxgi_device_get_adapter(&dxgi) {
        Ok(a) => a,
        Err(_) => {
            unsafe { sys::DestroyWindow(window) };
            return 5;
        }
    };
    let factory: ComPtr<IDXGIFactory2> = match dxgi_object_get_parent(&adapter, &IID_IDXGI_FACTORY2)
    {
        Ok(f) => f,
        Err(_) => {
            unsafe { sys::DestroyWindow(window) };
            return 6;
        }
    };

    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: 320,
        Height: 240,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        Stereo: 0,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        Scaling: 0,
        SwapEffect: if flip {
            DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL
        } else {
            DXGI_SWAP_EFFECT_DISCARD
        },
        AlphaMode: 0,
        Flags: if waitable {
            DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT
        } else {
            0
        },
    };
    let swap = match factory2_create_swap_chain_for_hwnd(&factory, &device, window, &desc) {
        Ok(s) => {
            log.line(&format!(
                "swapchain=0x00000000 flip={} waitable={}",
                u32::from(flip),
                u32::from(waitable)
            ));
            s
        }
        Err(hr) => {
            log.line(&format!(
                "swapchain=0x{:08x} flip={} waitable={}",
                hr as u32,
                u32::from(flip),
                u32::from(waitable)
            ));
            unsafe { sys::DestroyWindow(window) };
            return 7;
        }
    };

    let mut ready: HANDLE = ptr::null_mut();
    let _swap2 = if waitable {
        let s2: ComPtr<IDXGISwapChain2> = match swap.query_interface(&IID_IDXGI_SWAP_CHAIN2) {
            Ok(s) => s,
            Err(_) => {
                unsafe { sys::DestroyWindow(window) };
                return 8;
            }
        };
        let hr = swap_chain2_set_max_latency(&s2, 1);
        log.line(&format!("maximum_latency=0x{:08x}", hr as u32));
        ready = swap_chain2_get_waitable_object(&s2);
        if ready.is_null() {
            unsafe { sys::DestroyWindow(window) };
            return 9;
        }
        Some(s2)
    } else {
        None
    };

    let back: ComPtr<ID3D11Texture2D> = match swap_chain1_get_buffer(&swap, 0, &IID_ID3D11_TEXTURE2D)
    {
        Ok(b) => b,
        Err(_) => {
            if !ready.is_null() {
                unsafe { sys::CloseHandle(ready) };
            }
            unsafe { sys::DestroyWindow(window) };
            return 10;
        }
    };
    let view = match dev_create_rtv(&device, &back) {
        Ok(v) => v,
        Err(_) => {
            if !ready.is_null() {
                unsafe { sys::CloseHandle(ready) };
            }
            unsafe { sys::DestroyWindow(window) };
            return 11;
        }
    };

    let mut frames = 0u32;
    let mut result = 0u8;
    for i in 0..12u32 {
        if !ready.is_null() {
            let status = wait_frame(ready);
            log.line(&format!("frame={i} wait=0x{status:08x}"));
            if status != WAIT_OBJECT_0 {
                result = 12;
                break;
            }
        }
        let color = [if (i & 1) != 0 { 0.2f32 } else { 0.8 }, 0.4, 0.6, 1.0];
        ctx_clear_rtv(&context, &view, &color);
        let hr = swap_chain1_present(&swap, 1, 0);
        log.line(&format!("frame={i} present=0x{:08x}", hr as u32));
        if failed(hr) {
            result = 13;
            break;
        }
        frames += 1;
        pump_messages();
    }

    log.line(&format!(
        "presented_frames={frames} removed=0x{:08x} result={result}",
        dev_get_device_removed_reason(&device) as u32
    ));
    ctx_clear_state(&context);
    ctx_flush(&context);
    drop(view);
    drop(back);
    if !ready.is_null() {
        unsafe { sys::CloseHandle(ready) };
    }
    drop(_swap2);
    drop(swap);
    unsafe {
        sys::DestroyWindow(window);
    }
    result
}

fn main() -> ExitCode {
    ExitCode::from(run())
}
