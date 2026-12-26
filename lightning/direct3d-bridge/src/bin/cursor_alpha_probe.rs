//! Module: lightning.direct3d_bridge.cursor_alpha_probe
//! Purpose: Pure-Rust replacement for `lightning/validation/cursor-alpha-probe.c`.
//! Created: 2026-12-25
//! Architecture: Compares Windows cursor alpha compositing against pixels received by the KMD
//! using only a transient process-owned cursor and window (supports `--busy` and `--output FILE`).

use core::ffi::c_void;
use core::ptr;
use std::{env, process::ExitCode};

use lightning_direct3d_bridge::{
    d3d_common::{find_output_arg, pump_messages, OutputLog},
    win_ffi::*,
};

fn run() -> u8 {
    let args: Vec<String> = env::args().skip(1).collect();
    let busy = args.iter().any(|a| a == "--busy");
    let mut log = match OutputLog::open_optional(find_output_arg(&args)) {
        Ok(l) => l,
        Err(_) => return 1,
    };

    let mut info = BITMAPINFO::default();
    info.bmiHeader.biSize = core::mem::size_of::<BITMAPINFOHEADER>() as DWORD;
    info.bmiHeader.biWidth = 32;
    info.bmiHeader.biHeight = -32;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;

    unsafe {
        let mut src_bits: *mut c_void = ptr::null_mut();
        let mut dst_bits: *mut c_void = ptr::null_mut();
        let color = sys::CreateDIBSection(
            ptr::null_mut(),
            &info,
            DIB_RGB_COLORS,
            &mut src_bits,
            ptr::null_mut(),
            0,
        );
        let backing = sys::CreateDIBSection(
            ptr::null_mut(),
            &info,
            DIB_RGB_COLORS,
            &mut dst_bits,
            ptr::null_mut(),
            0,
        );
        let mask_bits = [0u8; 128];
        let mask = sys::CreateBitmap(32, 32, 1, 1, mask_bits.as_ptr() as *const c_void);
        if color.is_null() || backing.is_null() || mask.is_null()
            || src_bits.is_null() || dst_bits.is_null()
        {
            return 2;
        }

        let source = core::slice::from_raw_parts_mut(src_bits as *mut u32, 32 * 32);
        let target = core::slice::from_raw_parts_mut(dst_bits as *mut u32, 32 * 32);
        for y in 0..32usize {
            for x in 0..32usize {
                source[y * 32 + x] = if x < 16 {
                    if y < 16 { 0x8040_0000 } else { 0x4000_2000 }
                } else if y < 16 {
                    0xFF00_00FF
                } else {
                    0
                };
                target[y * 32 + x] = 0xFF80_8080;
            }
        }

        let mut icon = ICONINFO {
            fIcon: 0,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let owned_cursor = sys::CreateIconIndirect(&mut icon);
        if owned_cursor.is_null() {
            return 3;
        }

        let dc = sys::CreateCompatibleDC(ptr::null_mut());
        let old = sys::SelectObject(dc, backing as HGDIOBJ);
        if sys::DrawIconEx(dc, 0, 0, owned_cursor, 32, 32, 0, ptr::null_mut(), DI_NORMAL) == 0 {
            return 4;
        }
        sys::GdiFlush();
        log.line(&format!(
            "source_red=0x{:08x} source_green=0x{:08x} windows_red=0x{:08x} windows_green=0x{:08x}",
            source[0],
            source[16 * 32],
            target[0],
            target[16 * 32]
        ));
        sys::SelectObject(dc, old);
        sys::DeleteDC(dc);

        let cursor = if busy {
            let c = sys::LoadCursorW(ptr::null_mut(), IDC_WAIT as *const WCHAR);
            if c.is_null() {
                return 5;
            }
            c
        } else {
            owned_cursor
        };

        let class_name = to_wide("LightningCursorAlphaProbe");
        let title = to_wide(if busy {
            "Animated busy cursor test - move pointer inside"
        } else {
            "Cursor alpha test - move pointer inside"
        });
        let hinst = sys::GetModuleHandleW(ptr::null());
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: sys::DefWindowProcW,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: ptr::null_mut(),
            hCursor: cursor,
            hbrBackground: (COLOR_WINDOW + 1) as HANDLE,
            lpszMenuName: ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        sys::RegisterClassW(&wc);
        let window = sys::CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            320,
            200,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ptr::null_mut(),
        );
        sys::ShowWindow(window, SW_SHOWNORMAL);
        let previous = sys::SetCursor(cursor);
        log.line(&format!("cursor_published=1 pid={}", sys::GetCurrentProcessId()));

        let until = sys::GetTickCount64() + 120_000;
        while sys::IsWindow(window) != 0 && sys::GetTickCount64() < until {
            pump_messages();
            sys::Sleep(10);
        }

        sys::SetCursor(previous);
        sys::DestroyWindow(window);
        sys::UnregisterClassW(class_name.as_ptr(), hinst);
        sys::DestroyCursor(owned_cursor);
        sys::DeleteObject(color as HGDIOBJ);
        sys::DeleteObject(backing as HGDIOBJ);
        sys::DeleteObject(mask as HGDIOBJ);
        log.line("result=0");
    }
    0
}

fn main() -> ExitCode {
    ExitCode::from(run())
}
