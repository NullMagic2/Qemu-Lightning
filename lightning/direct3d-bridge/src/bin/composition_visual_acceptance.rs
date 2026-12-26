//! Module: lightning.direct3d_bridge.composition_visual_acceptance
//! Purpose: Pure-Rust replacement for `composition_visual_acceptance.cpp`.
//! Created: 2026-12-25
//! Architecture: Builds all 13 DirectComposition visual tree scenes (baseline, offset, translate,
//! scale, rotate, matrix, rectangle clip, opacity, child ordering above/below, remove children,
//! clear/restore content), captures the window client rectangle via GDI, and verifies every
//! pixel using `pixel_verify::verify_visual_scene_bgra`.

use core::ffi::c_void;
use core::ptr;
use std::{env, fs::File, io::Write, process::ExitCode};

use lightning_direct3d_bridge::{
    d3d_common::{
        d2d1_create_factory1, dcomp_create_device2, dev_get_device_removed_reason, dwm_flush,
        open_d3d11_device, pump_messages,
    },
    pixel_verify::{verify_visual_scene_bgra, VisualLayer},
    win_ffi::*,
};

const CANVAS_W: u32 = 256;
const CANVAS_H: u32 = 192;
const CHILD_W: u32 = 64;
const CHILD_H: u32 = 48;
const FRAME_SETTLE_MS: u32 = 120;
const COLOR_TOLERANCE: i32 = 2;

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: UINT, wp: usize, lp: isize) -> isize {
    if msg == WM_PAINT {
        let mut ps = PAINTSTRUCT::default();
        sys::BeginPaint(hwnd, &mut ps);
        sys::EndPaint(hwnd, &ps);
        return 0;
    }
    sys::DefWindowProcW(hwnd, msg, wp, lp)
}

struct VisualRunner {
    failures: u32,
    log: Option<File>,
}

impl VisualRunner {
    fn new(log_path: &str) -> Self {
        Self {
            failures: 0,
            log: File::create(log_path).ok(),
        }
    }
    fn emit(&mut self, line: &str) {
        println!("{line}");
        if let Some(f) = self.log.as_mut() {
            let _ = writeln!(f, "{line}");
        }
    }
    fn check(&mut self, hr: HRESULT, phase: &str) -> bool {
        let ok = succeeded(hr);
        if !ok {
            self.failures += 1;
        }
        self.emit(&format!(
            "{} {phase}={:08x}",
            if ok { "PASS" } else { "FAIL" },
            hr as u32
        ));
        ok
    }

    fn make_surface(
        &mut self,
        comp: &ComPtr<IDCompositionDevice>,
        width: u32,
        height: u32,
        color: D2D1_COLOR_F,
    ) -> Option<ComPtr<IDCompositionSurface>> {
        unsafe {
            let create_surf: unsafe extern "system" fn(
                *mut c_void,
                u32,
                u32,
                u32,
                u32,
                *mut *mut IDCompositionSurface,
            ) -> HRESULT = com_vtbl_slot(comp.as_ptr() as *mut c_void, 8);
            let mut surf_raw = ptr::null_mut();
            if !self.check(
                create_surf(
                    comp.as_ptr() as *mut c_void,
                    width,
                    height,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                    &mut surf_raw,
                ),
                "create_surface",
            ) || surf_raw.is_null()
            {
                return None;
            }
            let surf = ComPtr::from_raw(surf_raw);
            let begin_draw: unsafe extern "system" fn(
                *mut c_void,
                *const RECT,
                *const GUID,
                *mut *mut c_void,
                *mut POINT,
            ) -> HRESULT = com_vtbl_slot(surf.as_ptr() as *mut c_void, 3);
            let end_draw: unsafe extern "system" fn(*mut c_void) -> HRESULT =
                com_vtbl_slot(surf.as_ptr() as *mut c_void, 4);

            let mut d2d_raw = ptr::null_mut();
            let mut offset = POINT::default();
            if self.check(
                begin_draw(
                    surf.as_ptr() as *mut c_void,
                    ptr::null(),
                    &IID_ID2D1_DEVICE_CONTEXT,
                    &mut d2d_raw,
                    &mut offset,
                ),
                "surface_begin",
            ) && !d2d_raw.is_null()
            {
                {
                    let drawing: ComPtr<ID2D1DeviceContext> = ComPtr::from_raw(d2d_raw as *mut _);
                    let p = drawing.as_ptr() as *mut c_void;
                    let identity = D2D1_MATRIX_3X2_F {
                        m11: 1.0,
                        m12: 0.0,
                        m21: 0.0,
                        m22: 1.0,
                        dx: 0.0,
                        dy: 0.0,
                    };
                    let tile = D2D1_RECT_F {
                        left: offset.x as f32,
                        top: offset.y as f32,
                        right: offset.x as f32 + width as f32,
                        bottom: offset.y as f32 + height as f32,
                    };
                    let set_xform: unsafe extern "system" fn(*mut c_void, *const D2D1_MATRIX_3X2_F) =
                        com_vtbl_slot(p, 30);
                    let set_dpi: unsafe extern "system" fn(*mut c_void, f32, f32) =
                        com_vtbl_slot(p, 51);
                    let set_aa: unsafe extern "system" fn(*mut c_void, u32) = com_vtbl_slot(p, 32);
                    let create_brush: unsafe extern "system" fn(
                        *mut c_void,
                        *const D2D1_COLOR_F,
                        *const c_void,
                        *mut *mut ID2D1SolidColorBrush,
                    ) -> HRESULT = com_vtbl_slot(p, 8);
                    let fill_rect: unsafe extern "system" fn(
                        *mut c_void,
                        *const D2D1_RECT_F,
                        *mut ID2D1SolidColorBrush,
                    ) = com_vtbl_slot(p, 17);

                    set_xform(p, &identity);
                    set_dpi(p, 96.0, 96.0);
                    set_aa(p, D2D1_ANTIALIAS_MODE_ALIASED);
                    let mut brush_raw = ptr::null_mut();
                    if self.check(
                        create_brush(p, &color, ptr::null(), &mut brush_raw),
                        "surface_brush",
                    ) && !brush_raw.is_null()
                    {
                        let brush = ComPtr::from_raw(brush_raw);
                        fill_rect(p, &tile, brush.as_ptr());
                    }
                }
                self.check(end_draw(surf.as_ptr() as *mut c_void), "surface_end");
            }
            Some(surf)
        }
    }

    fn check_scene(
        &mut self,
        comp: &ComPtr<IDCompositionDevice>,
        window: HWND,
        phase: &str,
        layers: &[VisualLayer],
    ) {
        unsafe {
            let p = comp.as_ptr() as *mut c_void;
            let commit: unsafe extern "system" fn(*mut c_void) -> HRESULT = com_vtbl_slot(p, 3);
            let wait: unsafe extern "system" fn(*mut c_void) -> HRESULT = com_vtbl_slot(p, 4);
            if !self.check(commit(p), "commit")
                || !self.check(wait(p), "commit_completion")
                || !self.check(dwm_flush(), "dwm_flush")
            {
                return;
            }
            pump_messages();
            sys::Sleep(FRAME_SETTLE_MS);
            let mut origin = POINT::default();
            sys::ClientToScreen(window, &mut origin);
            let screen = sys::GetDC(ptr::null_mut());
            let memory = if !screen.is_null() {
                sys::CreateCompatibleDC(screen)
            } else {
                ptr::null_mut()
            };
            let mut info = BITMAPINFO::default();
            info.bmiHeader.biSize = core::mem::size_of::<BITMAPINFOHEADER>() as DWORD;
            info.bmiHeader.biWidth = CANVAS_W as i32;
            info.bmiHeader.biHeight = -(CANVAS_H as i32);
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            let mut bits: *mut c_void = ptr::null_mut();
            let bitmap = if !screen.is_null() {
                sys::CreateDIBSection(
                    screen,
                    &info,
                    DIB_RGB_COLORS,
                    &mut bits,
                    ptr::null_mut(),
                    0,
                )
            } else {
                ptr::null_mut()
            };
            let prev = if !memory.is_null() && !bitmap.is_null() {
                sys::SelectObject(memory, bitmap as HGDIOBJ)
            } else {
                ptr::null_mut()
            };
            let captured = !prev.is_null()
                && (prev as isize) != -1
                && !bits.is_null()
                && sys::BitBlt(
                    memory,
                    0,
                    0,
                    CANVAS_W as i32,
                    CANVAS_H as i32,
                    screen,
                    origin.x,
                    origin.y,
                    SRCCOPY | CAPTUREBLT,
                ) != 0;

            let mut incorrect = 0u32;
            if captured {
                sys::GdiFlush();
                let pixels = core::slice::from_raw_parts(
                    bits as *const u8,
                    (CANVAS_W * CANVAS_H * 4) as usize,
                );
                let (bad, first) =
                    verify_visual_scene_bgra(pixels, CANVAS_W, CANVAS_H, layers, COLOR_TOLERANCE);
                incorrect = bad;
                if let Some(m) = first {
                    self.emit(&format!(
                        "FIRST_PIXEL {phase} xy={},{} actual={},{},{} expected={},{},{}",
                        m.x,
                        m.y,
                        m.actual[0],
                        m.actual[1],
                        m.actual[2],
                        m.expected[0],
                        m.expected[1],
                        m.expected[2]
                    ));
                }
            }
            let ok = captured && incorrect == 0;
            self.emit(&format!(
                "{} SCENE {phase} checked={} incorrect={incorrect} captured={}",
                if ok { "PASS" } else { "FAIL" },
                if captured { CANVAS_W * CANVAS_H } else { 0 },
                u32::from(captured)
            ));
            if !ok {
                self.failures += 1;
            }
            if !prev.is_null() && (prev as isize) != -1 {
                sys::SelectObject(memory, prev);
            }
            if !bitmap.is_null() {
                sys::DeleteObject(bitmap as HGDIOBJ);
            }
            if !memory.is_null() {
                sys::DeleteDC(memory);
            }
            if !screen.is_null() {
                sys::ReleaseDC(ptr::null_mut(), screen);
            }
        }
    }
}

fn run() -> u8 {
    let warp = env::args().any(|a| a == "--warp");
    let mut r = VisualRunner::new(if warp {
        "C:\\Users\\Public\\QemuLightning-visual-warp.txt"
    } else {
        "C:\\Users\\Public\\QemuLightning-visual-hardware.txt"
    });
    unsafe {
        sys::SetProcessDPIAware();
    }

    let levels = [D3D_FEATURE_LEVEL_10_1];
    let (_factory, _adapter, device, _achieved, _context) =
        match open_d3d11_device(warp, D3D11_CREATE_DEVICE_BGRA_SUPPORT, &levels) {
            Ok(v) => v,
            Err(hr) => {
                r.check(hr, "d3d_device");
                return 3;
            }
        };
    let dxgi: ComPtr<IDXGIDevice> = match device.query_interface(&IID_IDXGI_DEVICE) {
        Ok(d) => d,
        Err(hr) => {
            r.check(hr, "dxgi_device");
            return 3;
        }
    };
    let d2d_factory = match d2d1_create_factory1() {
        Ok(f) => f,
        Err(hr) => {
            r.check(hr, "d2d_factory");
            return 3;
        }
    };
    let d2d = unsafe {
        let f: unsafe extern "system" fn(*mut c_void, *mut IDXGIDevice, *mut *mut ID2D1Device) -> HRESULT =
            com_vtbl_slot(d2d_factory.as_ptr() as *mut c_void, 17);
        let mut raw = ptr::null_mut();
        let hr = f(d2d_factory.as_ptr() as *mut c_void, dxgi.as_ptr(), &mut raw);
        if !r.check(hr, "d2d_device") || raw.is_null() {
            return 3;
        }
        ComPtr::from_raw(raw)
    };
    let comp = match dcomp_create_device2::<IDCompositionDevice>(
        d2d.as_ptr() as *mut c_void,
        &IID_IDCOMPOSITION_DEVICE,
    ) {
        Ok(c) => {
            r.check(S_OK, "composition_device");
            c
        }
        Err(hr) => {
            r.check(hr, "composition_device");
            return 3;
        }
    };

    let class_name = to_wide("QemuLightningCompositionVisualAcceptance");
    let title = to_wide("Qemu Lightning composition pixel test");
    let window = unsafe {
        let hinst = sys::GetModuleHandleW(ptr::null());
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: wnd_proc,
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
            return 4;
        }
        let hwnd = sys::CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            80,
            80,
            CANVAS_W as i32,
            CANVAS_H as i32,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ptr::null_mut(),
        );
        if hwnd.is_null() {
            return 5;
        }
        sys::ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        sys::UpdateWindow(hwnd);
        hwnd
    };

    let blue = D2D1_COLOR_F { r: 0.0, g: 0.0, b: 1.0, a: 1.0 };
    let red = D2D1_COLOR_F { r: 1.0, g: 0.0, b: 0.0, a: 1.0 };
    let green = D2D1_COLOR_F { r: 0.0, g: 1.0, b: 0.0, a: 1.0 };
    let (Some(bg), Some(fg), Some(cover)) = (
        r.make_surface(&comp, CANVAS_W, CANVAS_H, blue),
        r.make_surface(&comp, CHILD_W, CHILD_H, red),
        r.make_surface(&comp, 32, 32, green),
    ) else {
        unsafe { sys::DestroyWindow(window) };
        return 6;
    };

    unsafe {
        let cp = comp.as_ptr() as *mut c_void;
        let create_target: unsafe extern "system" fn(
            *mut c_void,
            HWND,
            BOOL,
            *mut *mut IDCompositionTarget,
        ) -> HRESULT = com_vtbl_slot(cp, 6);
        let create_visual: unsafe extern "system" fn(
            *mut c_void,
            *mut *mut IDCompositionVisual,
        ) -> HRESULT = com_vtbl_slot(cp, 7);
        let create_translate: unsafe extern "system" fn(
            *mut c_void,
            *mut *mut IDCompositionTranslateTransform,
        ) -> HRESULT = com_vtbl_slot(cp, 12);
        let create_scale: unsafe extern "system" fn(
            *mut c_void,
            *mut *mut IDCompositionScaleTransform,
        ) -> HRESULT = com_vtbl_slot(cp, 13);
        let create_rotate: unsafe extern "system" fn(
            *mut c_void,
            *mut *mut IDCompositionRotateTransform,
        ) -> HRESULT = com_vtbl_slot(cp, 14);
        let create_effect: unsafe extern "system" fn(
            *mut c_void,
            *mut *mut IDCompositionEffectGroup,
        ) -> HRESULT = com_vtbl_slot(cp, 23);
        let get_stats: unsafe extern "system" fn(
            *mut c_void,
            *mut DCOMPOSITION_FRAME_STATISTICS,
        ) -> HRESULT = com_vtbl_slot(cp, 5);
        let commit: unsafe extern "system" fn(*mut c_void) -> HRESULT = com_vtbl_slot(cp, 3);

        let (mut target_raw, mut root_raw, mut child_raw, mut overlay_raw) = (
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
        if !r.check(create_target(cp, window, 1, &mut target_raw), "target")
            || !r.check(create_visual(cp, &mut root_raw), "root")
            || !r.check(create_visual(cp, &mut child_raw), "child")
            || !r.check(create_visual(cp, &mut overlay_raw), "overlay")
        {
            sys::DestroyWindow(window);
            return 6;
        }
        let target = ComPtr::from_raw(target_raw);
        let root = ComPtr::from_raw(root_raw);
        let child = ComPtr::from_raw(child_raw);
        let overlay = ComPtr::from_raw(overlay_raw);

        // Verified IDCompositionVisual vtable slots:
        // [3] SetOffsetX(f32), [5] SetOffsetY(f32), [7] SetTransform(&D2D1_MATRIX_3X2_F),
        // [8] SetTransform(*mut c_void), [10] SetEffect(*mut c_void),
        // [13] SetClip(&D2D1_RECT_F), [14] SetClip(*mut c_void),
        // [15] SetContent(*mut c_void), [16] AddVisual, [17] RemoveVisual, [18] RemoveAllVisuals.
        let v_set_ox = |v: &ComPtr<IDCompositionVisual>, x: f32| -> HRESULT {
            let f: unsafe extern "system" fn(*mut c_void, f32) -> HRESULT =
                com_vtbl_slot(v.as_ptr() as *mut c_void, 3);
            f(v.as_ptr() as *mut c_void, x)
        };
        let v_set_oy = |v: &ComPtr<IDCompositionVisual>, y: f32| -> HRESULT {
            let f: unsafe extern "system" fn(*mut c_void, f32) -> HRESULT =
                com_vtbl_slot(v.as_ptr() as *mut c_void, 5);
            f(v.as_ptr() as *mut c_void, y)
        };
        let v_set_mat = |v: &ComPtr<IDCompositionVisual>, m: &D2D1_MATRIX_3X2_F| -> HRESULT {
            let f: unsafe extern "system" fn(*mut c_void, *const D2D1_MATRIX_3X2_F) -> HRESULT =
                com_vtbl_slot(v.as_ptr() as *mut c_void, 7);
            f(v.as_ptr() as *mut c_void, m)
        };
        let v_set_xform = |v: &ComPtr<IDCompositionVisual>, t: *mut c_void| -> HRESULT {
            let f: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT =
                com_vtbl_slot(v.as_ptr() as *mut c_void, 8);
            f(v.as_ptr() as *mut c_void, t)
        };
        let v_set_effect = |v: &ComPtr<IDCompositionVisual>, e: *mut c_void| -> HRESULT {
            let f: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT =
                com_vtbl_slot(v.as_ptr() as *mut c_void, 10);
            f(v.as_ptr() as *mut c_void, e)
        };
        let v_set_clip_rect = |v: &ComPtr<IDCompositionVisual>, rc: &D2D1_RECT_F| -> HRESULT {
            let f: unsafe extern "system" fn(*mut c_void, *const D2D1_RECT_F) -> HRESULT =
                com_vtbl_slot(v.as_ptr() as *mut c_void, 13);
            f(v.as_ptr() as *mut c_void, rc)
        };
        let v_set_clip_obj = |v: &ComPtr<IDCompositionVisual>, c: *mut c_void| -> HRESULT {
            let f: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT =
                com_vtbl_slot(v.as_ptr() as *mut c_void, 14);
            f(v.as_ptr() as *mut c_void, c)
        };
        let v_set_content = |v: &ComPtr<IDCompositionVisual>, c: *mut c_void| -> HRESULT {
            let f: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT =
                com_vtbl_slot(v.as_ptr() as *mut c_void, 15);
            f(v.as_ptr() as *mut c_void, c)
        };
        let v_add = |parent: &ComPtr<IDCompositionVisual>,
                     vis: &ComPtr<IDCompositionVisual>,
                     above: BOOL,
                     ref_vis: *mut IDCompositionVisual|
         -> HRESULT {
            let f: unsafe extern "system" fn(
                *mut c_void,
                *mut IDCompositionVisual,
                BOOL,
                *mut IDCompositionVisual,
            ) -> HRESULT = com_vtbl_slot(parent.as_ptr() as *mut c_void, 16);
            f(parent.as_ptr() as *mut c_void, vis.as_ptr(), above, ref_vis)
        };
        let v_remove = |parent: &ComPtr<IDCompositionVisual>,
                        vis: &ComPtr<IDCompositionVisual>|
         -> HRESULT {
            let f: unsafe extern "system" fn(*mut c_void, *mut IDCompositionVisual) -> HRESULT =
                com_vtbl_slot(parent.as_ptr() as *mut c_void, 17);
            f(parent.as_ptr() as *mut c_void, vis.as_ptr())
        };
        let v_remove_all = |parent: &ComPtr<IDCompositionVisual>| -> HRESULT {
            let f: unsafe extern "system" fn(*mut c_void) -> HRESULT =
                com_vtbl_slot(parent.as_ptr() as *mut c_void, 18);
            f(parent.as_ptr() as *mut c_void)
        };
        let set_root: unsafe extern "system" fn(*mut c_void, *mut IDCompositionVisual) -> HRESULT =
            com_vtbl_slot(target.as_ptr() as *mut c_void, 3);

        let baseline = [VisualLayer { left: 32, top: 32, right: 96, bottom: 80, red: 255, green: 0, blue: 0 }];
        let moved = [VisualLayer { left: 64, top: 32, right: 128, bottom: 80, red: 255, green: 0, blue: 0 }];
        let scaled = [VisualLayer { left: 0, top: 0, right: 128, bottom: 96, red: 255, green: 0, blue: 0 }];
        let rotated = [VisualLayer { left: 8, top: 0, right: 56, bottom: 56, red: 255, green: 0, blue: 0 }];
        let clipped = [VisualLayer { left: 48, top: 40, right: 80, bottom: 72, red: 255, green: 0, blue: 0 }];
        let blended = [VisualLayer { left: 32, top: 32, right: 96, bottom: 80, red: 128, green: 0, blue: 128 }];
        let above = [
            baseline[0],
            VisualLayer { left: 48, top: 48, right: 80, bottom: 80, red: 0, green: 255, blue: 0 },
        ];

        r.check(v_set_content(&root, bg.as_ptr() as *mut c_void), "background_content");
        r.check(v_set_content(&child, fg.as_ptr() as *mut c_void), "child_content");
        r.check(v_set_ox(&child, 32.0), "child_x");
        r.check(v_set_oy(&child, 32.0), "child_y");
        r.check(v_add(&root, &child, 1, ptr::null_mut()), "add_child");
        r.check(set_root(target.as_ptr() as *mut c_void, root.as_ptr()), "set_root");
        r.check_scene(&comp, window, "baseline", &baseline);

        r.check(v_set_ox(&child, 64.0), "move_x");
        r.check_scene(&comp, window, "offset", &moved);
        r.check(v_set_ox(&child, 0.0), "reset_x");
        r.check(v_set_oy(&child, 0.0), "reset_y");

        let mut tr_raw = ptr::null_mut();
        if r.check(create_translate(cp, &mut tr_raw), "translation") && !tr_raw.is_null() {
            let tr = ComPtr::from_raw(tr_raw);
            let set_x: unsafe extern "system" fn(*mut c_void, f32) -> HRESULT =
                com_vtbl_slot(tr.as_ptr() as *mut c_void, 3);
            let set_y: unsafe extern "system" fn(*mut c_void, f32) -> HRESULT =
                com_vtbl_slot(tr.as_ptr() as *mut c_void, 5);
            r.check(set_x(tr.as_ptr() as *mut c_void, 32.0), "translate_x");
            r.check(set_y(tr.as_ptr() as *mut c_void, 32.0), "translate_y");
            r.check(v_set_xform(&child, tr.as_ptr() as *mut c_void), "set_translation");
            r.check_scene(&comp, window, "translation", &baseline);
        }

        let mut sc_raw = ptr::null_mut();
        if r.check(create_scale(cp, &mut sc_raw), "scale") && !sc_raw.is_null() {
            let sc = ComPtr::from_raw(sc_raw);
            let set_sx: unsafe extern "system" fn(*mut c_void, f32) -> HRESULT =
                com_vtbl_slot(sc.as_ptr() as *mut c_void, 3);
            let set_sy: unsafe extern "system" fn(*mut c_void, f32) -> HRESULT =
                com_vtbl_slot(sc.as_ptr() as *mut c_void, 5);
            r.check(set_sx(sc.as_ptr() as *mut c_void, 2.0), "scale_x");
            r.check(set_sy(sc.as_ptr() as *mut c_void, 2.0), "scale_y");
            r.check(v_set_xform(&child, sc.as_ptr() as *mut c_void), "set_scale");
            r.check_scene(&comp, window, "scale", &scaled);
        }

        let mut rot_raw = ptr::null_mut();
        if r.check(create_rotate(cp, &mut rot_raw), "rotation") && !rot_raw.is_null() {
            let rot = ComPtr::from_raw(rot_raw);
            let set_angle: unsafe extern "system" fn(*mut c_void, f32) -> HRESULT =
                com_vtbl_slot(rot.as_ptr() as *mut c_void, 3);
            let set_cx: unsafe extern "system" fn(*mut c_void, f32) -> HRESULT =
                com_vtbl_slot(rot.as_ptr() as *mut c_void, 5);
            let set_cy: unsafe extern "system" fn(*mut c_void, f32) -> HRESULT =
                com_vtbl_slot(rot.as_ptr() as *mut c_void, 7);
            r.check(set_cx(rot.as_ptr() as *mut c_void, CHILD_W as f32 / 2.0), "rotate_center_x");
            r.check(set_cy(rot.as_ptr() as *mut c_void, CHILD_H as f32 / 2.0), "rotate_center_y");
            r.check(set_angle(rot.as_ptr() as *mut c_void, 90.0), "rotate_angle");
            r.check(v_set_xform(&child, rot.as_ptr() as *mut c_void), "set_rotation");
            r.check_scene(&comp, window, "rotation", &rotated);
        }

        let matrix = D2D1_MATRIX_3X2_F { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, dx: 32.0, dy: 32.0 };
        r.check(v_set_mat(&child, &matrix), "set_matrix");
        r.check_scene(&comp, window, "matrix", &baseline);
        r.check(v_set_xform(&child, ptr::null_mut()), "clear_transform");
        r.check(v_set_ox(&child, 32.0), "restore_x");
        r.check(v_set_oy(&child, 32.0), "restore_y");

        let clip = D2D1_RECT_F { left: 16.0, top: 8.0, right: 48.0, bottom: 40.0 };
        r.check(v_set_clip_rect(&child, &clip), "set_clip");
        r.check_scene(&comp, window, "rectangle_clip", &clipped);
        r.check(v_set_clip_obj(&child, ptr::null_mut()), "clear_clip");

        let mut eff_raw = ptr::null_mut();
        if r.check(create_effect(cp, &mut eff_raw), "opacity_group") && !eff_raw.is_null() {
            let eff = ComPtr::from_raw(eff_raw);
            let set_opacity: unsafe extern "system" fn(*mut c_void, f32) -> HRESULT =
                com_vtbl_slot(eff.as_ptr() as *mut c_void, 3);
            r.check(set_opacity(eff.as_ptr() as *mut c_void, 0.5), "opacity_half");
            r.check(v_set_effect(&child, eff.as_ptr() as *mut c_void), "set_opacity");
            r.check_scene(&comp, window, "opacity", &blended);
            r.check(v_set_effect(&child, ptr::null_mut()), "clear_opacity");
        }

        r.check(v_set_content(&overlay, cover.as_ptr() as *mut c_void), "overlay_content");
        r.check(v_set_ox(&overlay, 48.0), "overlay_x");
        r.check(v_set_oy(&overlay, 48.0), "overlay_y");
        r.check(v_add(&root, &overlay, 1, child.as_ptr()), "overlay_above");
        r.check_scene(&comp, window, "child_order_above", &above);
        r.check(v_remove(&root, &overlay), "remove_overlay");
        r.check(v_add(&root, &overlay, 0, child.as_ptr()), "overlay_below");
        r.check_scene(&comp, window, "child_order_below", &baseline);
        r.check(v_remove_all(&root), "remove_all");
        r.check_scene(&comp, window, "remove_children", &[]);
        r.check(v_add(&root, &child, 1, ptr::null_mut()), "readd_child");
        r.check(v_set_content(&child, ptr::null_mut()), "clear_content");
        r.check_scene(&comp, window, "clear_content", &[]);
        r.check(v_set_content(&child, fg.as_ptr() as *mut c_void), "restore_content");
        r.check_scene(&comp, window, "restore_content", &baseline);

        let mut stats = DCOMPOSITION_FRAME_STATISTICS::default();
        r.check(get_stats(cp, &mut stats), "frame_statistics");
        let reason = dev_get_device_removed_reason(&device) as u32;
        r.emit(&format!(
            "DONE failures={} reason={reason:08x} warp={}",
            r.failures,
            u32::from(warp)
        ));
        let _ = set_root(target.as_ptr() as *mut c_void, ptr::null_mut());
        let _ = commit(cp);
        sys::DestroyWindow(window);
    }

    if r.failures != 0 { 7 } else { 0 }
}

fn main() -> ExitCode {
    ExitCode::from(run())
}
