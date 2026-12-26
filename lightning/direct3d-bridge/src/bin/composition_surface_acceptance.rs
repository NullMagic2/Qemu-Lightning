//! Module: lightning.direct3d_bridge.composition_surface_acceptance
//! Purpose: Pure-Rust replacement for `composition_surface_acceptance.cpp`.
//! Created: 2026-12-25
//! Architecture: Compares DirectComposition surface / virtual-surface allocation, resize, trim,
//! D3D11 tile rendering, and Direct2D BeginDraw/FillRectangle/Flush pixel readback across
//! BGRA8, RGBA8, and RGBA16F formats against fixed colors on Lightning or `--warp`.

use core::ffi::c_void;
use core::ptr;
use std::{env, fs::File, io::Write, process::ExitCode};

use lightning_direct3d_bridge::{
    d3d_common::{
        blob_bytes, ctx_clear_state, ctx_copy_subresource_region, ctx_draw,
        ctx_ia_set_input_layout, ctx_ia_set_primitive_topology, ctx_map,
        ctx_om_set_render_targets, ctx_ps_set_shader, ctx_rs_set_state, ctx_rs_set_viewport,
        ctx_unmap, ctx_vs_set_shader, d2d1_create_factory1, d3d_compile, dcomp_create_device,
        dcomp_create_device2, dev_create_pixel_shader, dev_create_rasterizer_state,
        dev_create_rtv, dev_create_texture2d, dev_create_vertex_shader,
        dev_get_device_removed_reason, open_d3d11_device, tex2d_get_desc,
    },
    pixel_verify::count_incorrect_dcomp_tile_pixels,
    win_ffi::*,
};

const WIDTH: u32 = 256;
const HEIGHT: u32 = 192;
const TILE_SHADER: &str = "float4 VS(uint id:SV_VertexID):SV_POSITION{\
    float2 p=float2((id<<1)&2,id&2);return float4(p*2-1,0,1);}\
    float4 PS():SV_TARGET{return float4(.25,.5,.75,1);}";

struct Runner {
    failures: u32,
    log: Option<File>,
}

impl Runner {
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

    fn verify_pixels(
        &mut self,
        dev: &ComPtr<ID3D11Device>,
        ctx: &ComPtr<ID3D11DeviceContext>,
        tex: &ComPtr<ID3D11Texture2D>,
        offset: POINT,
        width: u32,
        height: u32,
        format: u32,
    ) {
        let mut desc = tex2d_get_desc(tex);
        if offset.x < 0
            || offset.y < 0
            || (offset.x as u32) > desc.Width
            || (offset.y as u32) > desc.Height
            || width > desc.Width - (offset.x as u32)
            || height > desc.Height - (offset.y as u32)
        {
            self.check(E_INVALIDARG, "pixel_tile_bounds");
            return;
        }
        desc.Width = width;
        desc.Height = height;
        desc.MipLevels = 1;
        desc.ArraySize = 1;
        desc.SampleDesc.Count = 1;
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.MiscFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;

        let staging = match dev_create_texture2d(dev, &desc, None) {
            Ok(s) => {
                self.check(S_OK, "pixel_staging");
                s
            }
            Err(hr) => {
                self.check(hr, "pixel_staging");
                return;
            }
        };
        let src_box = D3D11_BOX {
            left: offset.x as u32,
            top: offset.y as u32,
            front: 0,
            right: offset.x as u32 + width,
            bottom: offset.y as u32 + height,
            back: 1,
        };
        ctx_copy_subresource_region(
            ctx,
            staging.as_ptr() as *mut c_void,
            0,
            0,
            0,
            0,
            tex.as_ptr() as *mut c_void,
            0,
            Some(&src_box),
        );
        let mapped = match ctx_map(ctx, staging.as_ptr() as *mut c_void, 0, D3D11_MAP_READ, 0) {
            Ok(m) => {
                self.check(S_OK, "pixel_readback");
                m
            }
            Err(hr) => {
                self.check(hr, "pixel_readback");
                return;
            }
        };
        let floating = format == DXGI_FORMAT_R16G16B16A16_FLOAT;
        let pixel_bytes = if floating { 8usize } else { 4usize };
        let row_pitch = mapped.RowPitch as usize;
        if mapped.pData.is_null() || row_pitch < (width as usize) * pixel_bytes {
            self.check(E_UNEXPECTED, "pixel_map_extent");
            ctx_unmap(ctx, staging.as_ptr() as *mut c_void, 0);
            return;
        }
        let bytes = unsafe {
            core::slice::from_raw_parts(mapped.pData as *const u8, row_pitch * height as usize)
        };
        let incorrect = count_incorrect_dcomp_tile_pixels(bytes, row_pitch, width, height, format);
        self.emit(&format!(
            "PIXELS format={format} checked={} incorrect={incorrect} offset={},{}",
            width * height,
            offset.x,
            offset.y
        ));
        if incorrect != 0 {
            self.failures += 1;
        }
        ctx_unmap(ctx, staging.as_ptr() as *mut c_void, 0);
    }

    fn draw_surface(
        &mut self,
        dev: &ComPtr<ID3D11Device>,
        ctx: &ComPtr<ID3D11DeviceContext>,
        surface: *mut IDCompositionSurface,
        format: u32,
        width: u32,
        height: u32,
        phase: &str,
    ) {
        // IDCompositionSurface: [3] BeginDraw, [4] EndDraw.
        let mut update_raw: *mut c_void = ptr::null_mut();
        let mut offset = POINT::default();
        let hr = unsafe {
            let begin_draw: unsafe extern "system" fn(
                *mut c_void,
                *const RECT,
                *const GUID,
                *mut *mut c_void,
                *mut POINT,
            ) -> HRESULT = com_vtbl_slot(surface as *mut c_void, 3);
            begin_draw(
                surface as *mut c_void,
                ptr::null(),
                &IID_IDXGI_SURFACE,
                &mut update_raw,
                &mut offset,
            )
        };
        if !self.check(hr, phase) || update_raw.is_null() {
            return;
        }
        let update: ComPtr<IDXGISurface> = unsafe { ComPtr::from_raw(update_raw as *mut _) };
        let tex_res: Result<ComPtr<ID3D11Texture2D>, HRESULT> =
            update.query_interface(&IID_ID3D11_TEXTURE2D);
        let tex = match tex_res {
            Ok(t) => {
                self.check(S_OK, "update_texture");
                Some(t)
            }
            Err(e) => {
                self.check(e, "update_texture");
                None
            }
        };
        if let Some(tex) = tex {
            match dev_create_rtv(dev, &tex) {
                Ok(view) => {
                    self.check(S_OK, "update_view");
                    let vs_code = d3d_compile(TILE_SHADER, "VS", "vs_4_0", 0);
                    let ps_code = d3d_compile(TILE_SHADER, "PS", "ps_4_0", 0);
                    let vs_blob = match vs_code {
                        Ok(b) => {
                            self.check(S_OK, "compile_vertex");
                            Some(b)
                        }
                        Err((e, _)) => {
                            self.check(e, "compile_vertex");
                            None
                        }
                    };
                    let ps_blob = match ps_code {
                        Ok(b) => {
                            self.check(S_OK, "compile_pixel");
                            Some(b)
                        }
                        Err((e, _)) => {
                            self.check(e, "compile_pixel");
                            None
                        }
                    };
                    let raster_desc = D3D11_RASTERIZER_DESC {
                        FillMode: D3D11_FILL_SOLID,
                        CullMode: D3D11_CULL_NONE,
                        DepthClipEnable: 1,
                        ..Default::default()
                    };
                    if let (Some(vb), Some(pb)) = (vs_blob, ps_blob) {
                        let vs = dev_create_vertex_shader(dev, blob_bytes(&vb));
                        let ps = dev_create_pixel_shader(dev, blob_bytes(&pb));
                        let raster = dev_create_rasterizer_state(dev, &raster_desc);
                        if let (Ok(vs), Ok(ps), Ok(raster)) = (vs, ps, raster) {
                            let vp = D3D11_VIEWPORT {
                                TopLeftX: offset.x as f32,
                                TopLeftY: offset.y as f32,
                                Width: width as f32,
                                Height: height as f32,
                                MinDepth: 0.0,
                                MaxDepth: 1.0,
                            };
                            ctx_om_set_render_targets(ctx, Some(&view));
                            ctx_ia_set_input_layout(ctx, ptr::null_mut());
                            ctx_ia_set_primitive_topology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                            ctx_vs_set_shader(ctx, vs.as_ptr());
                            ctx_ps_set_shader(ctx, ps.as_ptr());
                            ctx_rs_set_state(ctx, raster.as_ptr());
                            ctx_rs_set_viewport(ctx, &vp);
                            ctx_draw(ctx, 3, 0);
                            ctx_om_set_render_targets(ctx, None);
                            self.verify_pixels(dev, ctx, &tex, offset, width, height, format);
                            ctx_clear_state(ctx);
                        } else {
                            self.check(E_FAIL, "pipeline_objects");
                        }
                    }
                }
                Err(e) => {
                    self.check(e, "update_view");
                }
            }
        }
        let end_hr = unsafe {
            let end_draw: unsafe extern "system" fn(*mut c_void) -> HRESULT =
                com_vtbl_slot(surface as *mut c_void, 4);
            end_draw(surface as *mut c_void)
        };
        self.check(end_hr, "end_draw");
    }

    fn draw_direct2d(
        &mut self,
        dev: &ComPtr<ID3D11Device>,
        ctx: &ComPtr<ID3D11DeviceContext>,
        surface: *mut IDCompositionSurface,
        format: u32,
        width: u32,
        height: u32,
    ) {
        let mut d2d_raw: *mut c_void = ptr::null_mut();
        let mut offset = POINT::default();
        let hr = unsafe {
            let begin_draw: unsafe extern "system" fn(
                *mut c_void,
                *const RECT,
                *const GUID,
                *mut *mut c_void,
                *mut POINT,
            ) -> HRESULT = com_vtbl_slot(surface as *mut c_void, 3);
            begin_draw(
                surface as *mut c_void,
                ptr::null(),
                &IID_ID2D1_DEVICE_CONTEXT,
                &mut d2d_raw,
                &mut offset,
            )
        };
        if !self.check(hr, "d2d_begin") || d2d_raw.is_null() {
            return;
        }
        {
            let drawing: ComPtr<ID2D1DeviceContext> = unsafe { ComPtr::from_raw(d2d_raw as *mut _) };
            let p = drawing.as_ptr() as *mut c_void;
            let color = D2D1_COLOR_F { r: 0.25, g: 0.5, b: 0.75, a: 1.0 };
            let rect = D2D1_RECT_F {
                left: offset.x as f32,
                top: offset.y as f32,
                right: offset.x as f32 + width as f32,
                bottom: offset.y as f32 + height as f32,
            };
            let identity = D2D1_MATRIX_3X2_F {
                m11: 1.0,
                m12: 0.0,
                m21: 0.0,
                m22: 1.0,
                dx: 0.0,
                dy: 0.0,
            };
            // Verified ID2D1RenderTarget / ID2D1DeviceContext vtable slots:
            // [8] CreateSolidColorBrush, [17] FillRectangle, [30] SetTransform,
            // [32] SetAntialiasMode, [42] Flush, [51] SetDpi, [75] GetTarget.
            unsafe {
                let set_dpi: unsafe extern "system" fn(*mut c_void, f32, f32) =
                    com_vtbl_slot(p, 51);
                let set_xform: unsafe extern "system" fn(*mut c_void, *const D2D1_MATRIX_3X2_F) =
                    com_vtbl_slot(p, 30);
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
                let flush: unsafe extern "system" fn(*mut c_void, *mut u64, *mut u64) -> HRESULT =
                    com_vtbl_slot(p, 42);
                let get_target: unsafe extern "system" fn(*mut c_void, *mut *mut ID2D1Image) =
                    com_vtbl_slot(p, 75);

                set_dpi(p, 96.0, 96.0);
                set_xform(p, &identity);
                set_aa(p, D2D1_ANTIALIAS_MODE_ALIASED);

                let mut brush_raw = ptr::null_mut();
                if self.check(create_brush(p, &color, ptr::null(), &mut brush_raw), "d2d_brush")
                    && !brush_raw.is_null()
                {
                    let brush = ComPtr::from_raw(brush_raw);
                    fill_rect(p, &rect, brush.as_ptr());
                    self.check(flush(p, ptr::null_mut(), ptr::null_mut()), "d2d_flush");
                    let mut img_raw = ptr::null_mut();
                    get_target(p, &mut img_raw);
                    if img_raw.is_null() {
                        self.check(E_POINTER, "d2d_target_image");
                    } else {
                        let image = ComPtr::from_raw(img_raw);
                        if let Ok(bitmap) =
                            image.query_interface::<ID2D1Bitmap1>(&IID_ID2D1_BITMAP1)
                        {
                            self.check(S_OK, "d2d_target_bitmap");
                            // ID2D1Bitmap1::GetSurface is vtable slot 13.
                            let get_surf: unsafe extern "system" fn(
                                *mut c_void,
                                *mut *mut IDXGISurface,
                            ) -> HRESULT = com_vtbl_slot(bitmap.as_ptr() as *mut c_void, 13);
                            let mut surf_raw = ptr::null_mut();
                            if self.check(
                                get_surf(bitmap.as_ptr() as *mut c_void, &mut surf_raw),
                                "d2d_target_surface",
                            ) && !surf_raw.is_null()
                            {
                                let dxgi_surf = ComPtr::from_raw(surf_raw);
                                match dxgi_surf
                                    .query_interface::<ID3D11Texture2D>(&IID_ID3D11_TEXTURE2D)
                                {
                                    Ok(tex) => {
                                        self.check(S_OK, "d2d_target_texture");
                                        self.verify_pixels(dev, ctx, &tex, offset, width, height, format);
                                    }
                                    Err(e) => {
                                        self.check(e, "d2d_target_texture");
                                    }
                                }
                            }
                        } else {
                            self.check(E_FAIL, "d2d_target_bitmap");
                        }
                    }
                }
            }
        }
        let end_hr = unsafe {
            let end_draw: unsafe extern "system" fn(*mut c_void) -> HRESULT =
                com_vtbl_slot(surface as *mut c_void, 4);
            end_draw(surface as *mut c_void)
        };
        self.check(end_hr, "d2d_end");
    }
}

fn run() -> u8 {
    let warp = env::args().any(|a| a == "--warp");
    let mut r = Runner::new(if warp {
        "C:\\Users\\Public\\QemuLightning-dcomp-warp.txt"
    } else {
        "C:\\Users\\Public\\QemuLightning-dcomp-hardware.txt"
    });

    let levels = [D3D_FEATURE_LEVEL_10_1];
    let (_factory, _adapter, device, _achieved, context) =
        match open_d3d11_device(warp, D3D11_CREATE_DEVICE_BGRA_SUPPORT, &levels) {
            Ok(v) => v,
            Err(hr) => {
                r.check(hr, "device");
                return 3;
            }
        };
    let dxgi: ComPtr<IDXGIDevice> = match device.query_interface(&IID_IDXGI_DEVICE) {
        Ok(d) => d,
        Err(hr) => {
            r.check(hr, "dxgi_device");
            return 4;
        }
    };
    let comp = match dcomp_create_device(dxgi.as_ptr() as *mut c_void) {
        Ok(c) => {
            r.check(S_OK, "composition_v1");
            c
        }
        Err(hr) => {
            r.check(hr, "composition_v1");
            return 4;
        }
    };

    if let Ok(comp2) = dcomp_create_device2::<IDCompositionDesktopDevice>(
        dxgi.as_ptr() as *mut c_void,
        &IID_IDCOMPOSITION_DESKTOP_DEVICE,
    ) {
        r.check(S_OK, "composition_v2");
        unsafe {
            let p2 = comp2.as_ptr() as *mut c_void;
            // IDCompositionDevice2: [3] Commit, [7] CreateSurfaceFactory.
            let create_sf: unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                *mut *mut IDCompositionSurfaceFactory,
            ) -> HRESULT = com_vtbl_slot(p2, 7);
            let commit2: unsafe extern "system" fn(*mut c_void) -> HRESULT = com_vtbl_slot(p2, 3);
            let mut sf_raw = ptr::null_mut();
            if r.check(create_sf(p2, dxgi.as_ptr() as *mut c_void, &mut sf_raw), "surface_factory")
                && !sf_raw.is_null()
            {
                let sf = ComPtr::from_raw(sf_raw);
                let create_surf: unsafe extern "system" fn(
                    *mut c_void,
                    u32,
                    u32,
                    u32,
                    u32,
                    *mut *mut IDCompositionSurface,
                ) -> HRESULT = com_vtbl_slot(sf.as_ptr() as *mut c_void, 3);
                let mut surf_raw = ptr::null_mut();
                if r.check(
                    create_surf(
                        sf.as_ptr() as *mut c_void,
                        WIDTH,
                        HEIGHT,
                        DXGI_FORMAT_B8G8R8A8_UNORM,
                        DXGI_ALPHA_MODE_PREMULTIPLIED,
                        &mut surf_raw,
                    ),
                    "factory_surface",
                ) && !surf_raw.is_null()
                {
                    let surf = ComPtr::from_raw(surf_raw);
                    r.draw_surface(
                        &device,
                        &context,
                        surf.as_ptr(),
                        DXGI_FORMAT_B8G8R8A8_UNORM,
                        WIDTH,
                        HEIGHT,
                        "factory_begin_draw",
                    );
                }
            }
            r.check(commit2(p2), "commit_v2");
        }
    }

    let formats = [
        DXGI_FORMAT_B8G8R8A8_UNORM,
        DXGI_FORMAT_R8G8B8A8_UNORM,
        DXGI_FORMAT_R16G16B16A16_FLOAT,
    ];
    for &format in &formats {
        r.emit(&format!("FORMAT {format} warp={}", u32::from(warp)));
        unsafe {
            let p1 = comp.as_ptr() as *mut c_void;
            // IDCompositionDevice: [8] CreateSurface, [9] CreateVirtualSurface.
            let create_surf: unsafe extern "system" fn(
                *mut c_void,
                u32,
                u32,
                u32,
                u32,
                *mut *mut IDCompositionSurface,
            ) -> HRESULT = com_vtbl_slot(p1, 8);
            let create_vsurf: unsafe extern "system" fn(
                *mut c_void,
                u32,
                u32,
                u32,
                u32,
                *mut *mut IDCompositionVirtualSurface,
            ) -> HRESULT = com_vtbl_slot(p1, 9);

            let mut surf_raw = ptr::null_mut();
            if r.check(
                create_surf(
                    p1,
                    WIDTH,
                    HEIGHT,
                    format,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                    &mut surf_raw,
                ),
                "create_surface_v1",
            ) && !surf_raw.is_null()
            {
                let surf = ComPtr::from_raw(surf_raw);
                r.draw_surface(&device, &context, surf.as_ptr(), format, WIDTH, HEIGHT, "begin_draw_v1");
            }
            let mut vsurf_raw = ptr::null_mut();
            if r.check(
                create_vsurf(
                    p1,
                    WIDTH,
                    HEIGHT,
                    format,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                    &mut vsurf_raw,
                ),
                "create_virtual_v1",
            ) && !vsurf_raw.is_null()
            {
                let vsurf = ComPtr::from_raw(vsurf_raw);
                r.draw_surface(
                    &device,
                    &context,
                    vsurf.as_ptr() as *mut IDCompositionSurface,
                    format,
                    WIDTH,
                    HEIGHT,
                    "begin_virtual_v1",
                );
                // IDCompositionVirtualSurface: [8] Resize, [9] Trim.
                let resize: unsafe extern "system" fn(*mut c_void, u32, u32) -> HRESULT =
                    com_vtbl_slot(vsurf.as_ptr() as *mut c_void, 8);
                let trim: unsafe extern "system" fn(*mut c_void, *const RECT, u32) -> HRESULT =
                    com_vtbl_slot(vsurf.as_ptr() as *mut c_void, 9);
                r.check(
                    resize(vsurf.as_ptr() as *mut c_void, WIDTH * 2, HEIGHT * 2),
                    "resize_virtual",
                );
                let retained = RECT {
                    left: 0,
                    top: 0,
                    right: WIDTH as i32,
                    bottom: HEIGHT as i32,
                };
                r.check(trim(vsurf.as_ptr() as *mut c_void, &retained, 1), "trim_virtual");
            }
        }
    }

    if let Ok(d2d_factory) = d2d1_create_factory1() {
        r.check(S_OK, "d2d_factory");
        unsafe {
            // ID2D1Factory1::CreateDevice is slot 17.
            let create_d2d_dev: unsafe extern "system" fn(
                *mut c_void,
                *mut IDXGIDevice,
                *mut *mut ID2D1Device,
            ) -> HRESULT = com_vtbl_slot(d2d_factory.as_ptr() as *mut c_void, 17);
            let mut d2d_dev_raw = ptr::null_mut();
            if r.check(
                create_d2d_dev(
                    d2d_factory.as_ptr() as *mut c_void,
                    dxgi.as_ptr(),
                    &mut d2d_dev_raw,
                ),
                "d2d_device",
            ) && !d2d_dev_raw.is_null()
            {
                let d2d_dev = ComPtr::from_raw(d2d_dev_raw);
                if let Ok(d2d_comp) = dcomp_create_device2::<IDCompositionDesktopDevice>(
                    d2d_dev.as_ptr() as *mut c_void,
                    &IID_IDCOMPOSITION_DESKTOP_DEVICE,
                ) {
                    r.check(S_OK, "d2d_composition");
                    let pd = d2d_comp.as_ptr() as *mut c_void;
                    // IDCompositionDevice2: [3] Commit, [8] CreateSurface.
                    let create_surf: unsafe extern "system" fn(
                        *mut c_void,
                        u32,
                        u32,
                        u32,
                        u32,
                        *mut *mut IDCompositionSurface,
                    ) -> HRESULT = com_vtbl_slot(pd, 8);
                    let commit_d2d: unsafe extern "system" fn(*mut c_void) -> HRESULT =
                        com_vtbl_slot(pd, 3);
                    for &format in &formats {
                        r.emit(&format!("D2D_FORMAT {format} warp={}", u32::from(warp)));
                        let mut surf_raw = ptr::null_mut();
                        if r.check(
                            create_surf(
                                pd,
                                WIDTH,
                                HEIGHT,
                                format,
                                DXGI_ALPHA_MODE_PREMULTIPLIED,
                                &mut surf_raw,
                            ),
                            "d2d_surface",
                        ) && !surf_raw.is_null()
                        {
                            let surf = ComPtr::from_raw(surf_raw);
                            r.draw_direct2d(&device, &context, surf.as_ptr(), format, WIDTH, HEIGHT);
                        }
                    }
                    r.check(commit_d2d(pd), "d2d_commit");
                }
            }
        }
    }

    unsafe {
        let commit1: unsafe extern "system" fn(*mut c_void) -> HRESULT =
            com_vtbl_slot(comp.as_ptr() as *mut c_void, 3);
        r.check(commit1(comp.as_ptr() as *mut c_void), "commit_v1");
    }
    let reason = dev_get_device_removed_reason(&device) as u32;
    r.emit(&format!("DONE failures={} reason={reason:08x}", r.failures));
    if r.failures != 0 { 5 } else { 0 }
}

fn main() -> ExitCode {
    ExitCode::from(run())
}
