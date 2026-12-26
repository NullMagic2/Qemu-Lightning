//! Module: lightning.direct3d_bridge.native_d3d11_acceptance
//! Purpose: Pure-Rust replacement for `native_d3d11_acceptance.cpp`.
//! Created: 2026-12-25
//! Architecture: Exercises system `dxgi.dll` + `d3d11.dll` on the Lightning PCI adapter
//! (`0x1234:0x11F1`, or `--warp` harness control), verifying analytic triangle pixels,
//! `--dynamic-buffer` / `--initial-buffer` NO_OVERWRITE appends, `--index-discard` tiled
//! index replacement, and windowed `Present` timing (`--vsync`), emitting one JSON object.

use core::ffi::c_void;
use core::ptr;
use std::{env, process::ExitCode};

use lightning_direct3d_bridge::{
    d3d_common::{
        adapter_check_interface_support, bind_triangle_pipeline, create_dxgi_factory1,
        ctx_clear_rtv, ctx_clear_state, ctx_copy_resource, ctx_draw, ctx_draw_indexed, ctx_flush,
        ctx_ia_set_index_buffer, ctx_ia_set_vertex_buffer, ctx_map, ctx_om_set_render_targets,
        ctx_rs_set_viewport, ctx_unmap, d3d11_create_device, dev_create_buffer, dev_create_rtv,
        dev_create_texture2d, factory_create_swap_chain, find_lightning_adapter,
        make_triangle_vertices, pump_messages, swap_chain_get_buffer, swap_chain_present,
        wait_for_gpu_event, TriVertex,
    },
    packaging::quote_json,
    pixel_verify::{format_luid_hex, verify_triangle_rgba8},
    win_ffi::*,
};

const IMAGE_WIDTH: u32 = 64;
const IMAGE_HEIGHT: u32 = 64;
const WINDOW_WIDTH: u32 = 256;
const WINDOW_HEIGHT: u32 = 256;
const FRAME_COUNT: u32 = 300;
const DYNAMIC_BUFFER_BYTES: u32 = 1024 * 1024;
const DYNAMIC_APPENDS: usize = 32;
const DYNAMIC_CYCLES: usize = 4;
const INDEX_TILE_COLS: usize = 8;
const INDEX_TILE_ROWS: usize = 8;
const INDEX_TILE_VERTS: usize = 6;
const CLEAR_COLOR: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const BACKGROUND_COLOR: [u8; 4] = [0, 0, 255, 255];
const DRAW_COLOR: [u8; 4] = [64, 128, 192, 255];
const TRIANGLE_HALF_EXTENT: f32 = 0.5;
const EXIT_NO_ADAPTER: u8 = 2;
const EXIT_FAILED: u8 = 3;

struct JsonRunner {
    buf: String,
}

impl JsonRunner {
    fn new() -> Self {
        Self {
            buf: String::from("{"),
        }
    }
    fn push(&mut self, text: &str) {
        self.buf.push_str(text);
    }
    fn ok(&self, phase: &str) {
        eprintln!("ok {phase}");
    }
    fn fail_hr(&mut self, phase: &str, hr: HRESULT, code: u8) -> u8 {
        self.push(&format!(
            "\"result\":\"fail\",\"phase\":{},\"hresult\":\"0x{:08x}\"}}",
            quote_json(phase),
            hr as u32
        ));
        println!("{}", self.buf);
        code
    }
    fn pass(&mut self) -> u8 {
        self.push("\"result\":\"pass\"}");
        println!("{}", self.buf);
        0
    }
}

fn create_rgba_tex(
    dev: &ComPtr<ID3D11Device>,
    usage: u32,
    bind: u32,
    access: u32,
) -> Result<ComPtr<ID3D11Texture2D>, HRESULT> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: IMAGE_WIDTH,
        Height: IMAGE_HEIGHT,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: usage,
        BindFlags: bind,
        CPUAccessFlags: access,
        MiscFlags: 0,
    };
    dev_create_texture2d(dev, &desc, None)
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: UINT, wp: usize, lp: isize) -> isize {
    sys::DefWindowProcW(hwnd, msg, wp, lp)
}

fn run() -> u8 {
    let args: Vec<String> = env::args().skip(1).collect();
    let has_flag = |flag: &str| args.iter().any(|a| a == flag);
    let warp = has_flag("--warp");
    let initialized = has_flag("--initial-buffer");
    let dynamic = initialized || has_flag("--dynamic-buffer");
    let index_discard = has_flag("--index-discard");
    let sync_interval: u32 = if has_flag("--vsync") { 1 } else { 0 };

    let mut out = JsonRunner::new();
    let factory = match create_dxgi_factory1() {
        Ok(f) => {
            out.ok("CreateDXGIFactory1");
            f
        }
        Err(hr) => return out.fail_hr("CreateDXGIFactory1", hr, EXIT_FAILED),
    };

    let adapter = if warp {
        out.push("\"adapter\":\"WARP control\",");
        None
    } else {
        match find_lightning_adapter(&factory, true) {
            Ok(Some((index, adp, desc))) => {
                let name = from_wide_nul(&desc.Description);
                out.push(&format!(
                    "\"adapter\":{},\"adapter_index\":{},\"luid\":{},",
                    quote_json(&name),
                    index,
                    quote_json(&format_luid_hex(desc.AdapterLuid)),
                ));
                if let Ok(ver) = adapter_check_interface_support(&adp, &IID_IDXGI_DEVICE) {
                    let hi = ver.high_part() as u32;
                    let lo = ver.low_part();
                    out.push(&format!(
                        "\"umd_version\":\"{}.{}.{}.{}\",",
                        hi >> 16,
                        hi & 0xFFFF,
                        lo >> 16,
                        lo & 0xFFFF
                    ));
                }
                Some(adp)
            }
            Ok(None) => {
                return out.fail_hr(
                    "no Lightning 1234:11F1 hardware adapter",
                    DXGI_ERROR_NOT_FOUND,
                    EXIT_NO_ADAPTER,
                );
            }
            Err(hr) => return out.fail_hr("EnumAdapters1", hr, EXIT_FAILED),
        }
    };

    let levels = [D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0];
    let driver_type = if warp {
        D3D_DRIVER_TYPE_WARP
    } else {
        D3D_DRIVER_TYPE_UNKNOWN
    };
    let (device, achieved, context) =
        match d3d11_create_device(adapter.as_ref(), driver_type, 0, &levels) {
            Ok(v) => {
                out.ok("D3D11CreateDevice");
                v
            }
            Err(hr) => return out.fail_hr("D3D11CreateDevice", hr, EXIT_FAILED),
        };
    out.push(&format!(
        "\"feature_level\":\"{}_{}\",",
        (achieved >> 12) & 0xF,
        (achieved >> 8) & 0xF
    ));

    let target = match create_rgba_tex(&device, D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET, 0) {
        Ok(t) => t,
        Err(hr) => return out.fail_hr("CreateTexture2D(target)", hr, EXIT_FAILED),
    };
    let staging = match create_rgba_tex(&device, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ) {
        Ok(t) => t,
        Err(hr) => return out.fail_hr("CreateTexture2D(staging)", hr, EXIT_FAILED),
    };
    let view = match dev_create_rtv(&device, &target) {
        Ok(v) => {
            out.ok("CreateRenderTargetView");
            v
        }
        Err(hr) => return out.fail_hr("CreateRenderTargetView", hr, EXIT_FAILED),
    };
    if let Err((phase, hr)) =
        bind_triangle_pipeline(&device, &context, TRIANGLE_HALF_EXTENT, DRAW_COLOR)
    {
        return out.fail_hr(phase, hr, EXIT_FAILED);
    }
    let vp = D3D11_VIEWPORT {
        Width: IMAGE_WIDTH as f32,
        Height: IMAGE_HEIGHT as f32,
        MaxDepth: 1.0,
        ..Default::default()
    };
    ctx_rs_set_viewport(&context, &vp);
    ctx_om_set_render_targets(&context, Some(&view));

    if index_discard {
        if let Err((phase, hr)) =
            run_index_discard(&device, &context, &target, &staging, &view, &mut out)
        {
            return out.fail_hr(phase, hr, EXIT_FAILED);
        }
    } else if dynamic {
        if let Err((phase, hr)) =
            run_dynamic_buffers(&device, &context, &target, &view, initialized, &mut out)
        {
            return out.fail_hr(phase, hr, EXIT_FAILED);
        }
    } else {
        ctx_clear_rtv(&context, &view, &CLEAR_COLOR);
        ctx_draw(&context, 3, 0);
        ctx_copy_resource(
            &context,
            staging.as_ptr() as *mut c_void,
            target.as_ptr() as *mut c_void,
        );
        let mapped = match ctx_map(
            &context,
            staging.as_ptr() as *mut c_void,
            0,
            D3D11_MAP_READ,
            0,
        ) {
            Ok(m) => m,
            Err(hr) => return out.fail_hr("Map(staging)", hr, EXIT_FAILED),
        };
        let row_pitch = mapped.RowPitch as usize;
        if mapped.pData.is_null() || row_pitch < (IMAGE_WIDTH as usize) * 4 {
            ctx_unmap(&context, staging.as_ptr() as *mut c_void, 0);
            return out.fail_hr("Map(staging) layout", E_FAIL, EXIT_FAILED);
        }
        let bytes = unsafe {
            core::slice::from_raw_parts(mapped.pData as *const u8, row_pitch * IMAGE_HEIGHT as usize)
        };
        let check = verify_triangle_rgba8(
            bytes,
            row_pitch,
            IMAGE_WIDTH,
            IMAGE_HEIGHT,
            TRIANGLE_HALF_EXTENT,
            DRAW_COLOR,
            BACKGROUND_COLOR,
        );
        ctx_unmap(&context, staging.as_ptr() as *mut c_void, 0);
        match check {
            Ok(verified) if verified > 0 => {
                out.push(&format!(
                    "\"pixels\":\"pass\",\"verified_pixels\":{verified},"
                ));
            }
            Err(m) => {
                out.push(&format!(
                    "\"pixel_mismatch\":{{\"x\":{},\"y\":{},\"actual\":{:?},\"expected\":{:?}}},",
                    m.x, m.y, m.actual, m.expected
                ));
                return out.fail_hr("verify pixels", E_FAIL, EXIT_FAILED);
            }
            Ok(_) => return out.fail_hr("verify pixels", E_FAIL, EXIT_FAILED),
        }
    }

    ctx_om_set_render_targets(&context, None);
    drop(view);
    drop(staging);
    drop(target);

    if !dynamic && !index_discard {
        if let Err((phase, hr)) =
            run_present_loop(&factory, &device, &context, sync_interval, &mut out)
        {
            return out.fail_hr(phase, hr, EXIT_FAILED);
        }
    }
    ctx_clear_state(&context);
    ctx_flush(&context);
    out.pass()
}

fn run_dynamic_buffers(
    dev: &ComPtr<ID3D11Device>,
    ctx: &ComPtr<ID3D11DeviceContext>,
    target: &ComPtr<ID3D11Texture2D>,
    view: &ComPtr<ID3D11RenderTargetView>,
    initialized: bool,
    out: &mut JsonRunner,
) -> Result<(), (&'static str, HRESULT)> {
    let vertices = make_triangle_vertices(TRIANGLE_HALF_EXTENT, DRAW_COLOR);
    let vert_bytes = core::mem::size_of_val(&vertices);
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: DYNAMIC_BUFFER_BYTES,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_VERTEX_BUFFER,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE,
        ..Default::default()
    };
    let zeros = if initialized {
        vec![0u8; DYNAMIC_BUFFER_BYTES as usize]
    } else {
        Vec::new()
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: zeros.as_ptr() as *const c_void,
        ..Default::default()
    };
    let buffer = dev_create_buffer(dev, &desc, if initialized { Some(&init) } else { None })
        .map_err(|hr| ("CreateBuffer(dynamic)", hr))?;
    ctx_ia_set_vertex_buffer(
        ctx,
        0,
        buffer.as_ptr(),
        core::mem::size_of::<TriVertex>() as UINT,
        0,
    );
    let mut snapshots = Vec::with_capacity(DYNAMIC_APPENDS);
    for _ in 0..DYNAMIC_APPENDS {
        snapshots.push(
            create_rgba_tex(dev, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ)
                .map_err(|hr| ("CreateTexture2D(snapshot)", hr))?,
        );
    }

    let mut verified = 0u32;
    for _ in 0..DYNAMIC_CYCLES {
        for (index, snap) in snapshots.iter().enumerate() {
            let mode = if initialized || index > 0 {
                D3D11_MAP_WRITE_NO_OVERWRITE
            } else {
                D3D11_MAP_WRITE_DISCARD
            };
            let mapped = ctx_map(ctx, buffer.as_ptr() as *mut c_void, 0, mode, 0)
                .map_err(|hr| ("Map(dynamic)", hr))?;
            unsafe {
                ptr::copy_nonoverlapping(
                    vertices.as_ptr() as *const u8,
                    (mapped.pData as *mut u8).add(index * vert_bytes),
                    vert_bytes,
                );
            }
            ctx_unmap(ctx, buffer.as_ptr() as *mut c_void, 0);
            ctx_clear_rtv(ctx, view, &CLEAR_COLOR);
            ctx_draw(ctx, 3, (index * 3) as UINT);
            ctx_copy_resource(ctx, snap.as_ptr() as *mut c_void, target.as_ptr() as *mut c_void);
        }
        for snap in &snapshots {
            let mapped = ctx_map(ctx, snap.as_ptr() as *mut c_void, 0, D3D11_MAP_READ, 0)
                .map_err(|hr| ("Map(dynamic snapshot)", hr))?;
            let row_pitch = mapped.RowPitch as usize;
            let bytes = unsafe {
                core::slice::from_raw_parts(
                    mapped.pData as *const u8,
                    row_pitch * IMAGE_HEIGHT as usize,
                )
            };
            let n = verify_triangle_rgba8(
                bytes,
                row_pitch,
                IMAGE_WIDTH,
                IMAGE_HEIGHT,
                TRIANGLE_HALF_EXTENT,
                DRAW_COLOR,
                BACKGROUND_COLOR,
            )
            .map_err(|m| {
                out.push(&format!(
                    "\"pixel_mismatch\":{{\"x\":{},\"y\":{},\"actual\":{:?},\"expected\":{:?}}},",
                    m.x, m.y, m.actual, m.expected
                ));
                ("verify pixels", E_FAIL)
            })?;
            verified += n;
            ctx_unmap(ctx, snap.as_ptr() as *mut c_void, 0);
        }
    }
    out.push(&format!(
        "\"dynamic_initial_data\":{},\"dynamic_buffer_bytes\":{},\"dynamic_draws\":{},\"verified_pixels\":{},",
        initialized,
        DYNAMIC_BUFFER_BYTES,
        DYNAMIC_CYCLES * DYNAMIC_APPENDS,
        verified
    ));
    Ok(())
}

fn run_index_discard(
    dev: &ComPtr<ID3D11Device>,
    ctx: &ComPtr<ID3D11DeviceContext>,
    target: &ComPtr<ID3D11Texture2D>,
    staging: &ComPtr<ID3D11Texture2D>,
    view: &ComPtr<ID3D11RenderTargetView>,
    out: &mut JsonRunner,
) -> Result<(), (&'static str, HRESULT)> {
    const CORNERS: [[f32; 2]; INDEX_TILE_VERTS] = [
        [-1.0, -1.0],
        [-1.0, 1.0],
        [1.0, 1.0],
        [-1.0, -1.0],
        [1.0, 1.0],
        [1.0, -1.0],
    ];
    let color = [
        DRAW_COLOR[0] as f32 / 255.0,
        DRAW_COLOR[1] as f32 / 255.0,
        DRAW_COLOR[2] as f32 / 255.0,
        DRAW_COLOR[3] as f32 / 255.0,
    ];
    let mut vertices = Vec::with_capacity(INDEX_TILE_COLS * INDEX_TILE_ROWS * INDEX_TILE_VERTS);
    for row in 0..INDEX_TILE_ROWS {
        for col in 0..INDEX_TILE_COLS {
            for corner in CORNERS {
                vertices.push(TriVertex {
                    position: [
                        (corner[0] + 1.0 + (2 * col) as f32) / INDEX_TILE_COLS as f32 - 1.0,
                        (corner[1] + 1.0 + (2 * row) as f32) / INDEX_TILE_ROWS as f32 - 1.0,
                        0.5,
                        1.0,
                    ],
                    color,
                });
            }
        }
    }
    let mut desc = D3D11_BUFFER_DESC {
        ByteWidth: (vertices.len() * core::mem::size_of::<TriVertex>()) as UINT,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_VERTEX_BUFFER,
        ..Default::default()
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: vertices.as_ptr() as *const c_void,
        ..Default::default()
    };
    let vb = dev_create_buffer(dev, &desc, Some(&init))
        .map_err(|hr| ("CreateBuffer(index tiles)", hr))?;

    desc.ByteWidth = (INDEX_TILE_VERTS * core::mem::size_of::<u16>()) as UINT;
    desc.Usage = D3D11_USAGE_DYNAMIC;
    desc.BindFlags = D3D11_BIND_INDEX_BUFFER;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_WRITE;
    let ib = dev_create_buffer(dev, &desc, None)
        .map_err(|hr| ("CreateBuffer(discard indices)", hr))?;

    ctx_ia_set_vertex_buffer(
        ctx,
        0,
        vb.as_ptr(),
        core::mem::size_of::<TriVertex>() as UINT,
        0,
    );
    ctx_ia_set_index_buffer(ctx, ib.as_ptr(), DXGI_FORMAT_R16_UINT, 0);
    ctx_clear_rtv(ctx, view, &CLEAR_COLOR);

    for tile in 0..(INDEX_TILE_COLS * INDEX_TILE_ROWS) {
        let mapped = ctx_map(ctx, ib.as_ptr() as *mut c_void, 0, D3D11_MAP_WRITE_DISCARD, 0)
            .map_err(|hr| ("Map(discard indices)", hr))?;
        let slice =
            unsafe { core::slice::from_raw_parts_mut(mapped.pData as *mut u16, INDEX_TILE_VERTS) };
        for (i, slot) in slice.iter_mut().enumerate() {
            *slot = (tile * INDEX_TILE_VERTS + i) as u16;
        }
        ctx_unmap(ctx, ib.as_ptr() as *mut c_void, 0);
        ctx_draw_indexed(ctx, INDEX_TILE_VERTS as UINT, 0, 0);
    }

    ctx_copy_resource(
        ctx,
        staging.as_ptr() as *mut c_void,
        target.as_ptr() as *mut c_void,
    );
    let mapped = ctx_map(ctx, staging.as_ptr() as *mut c_void, 0, D3D11_MAP_READ, 0)
        .map_err(|hr| ("Map(index tiles)", hr))?;
    let row_pitch = mapped.RowPitch as usize;
    if mapped.pData.is_null() || row_pitch < (IMAGE_WIDTH as usize) * 4 {
        ctx_unmap(ctx, staging.as_ptr() as *mut c_void, 0);
        return Err(("Map(index tiles) layout", E_FAIL));
    }
    let bytes = unsafe {
        core::slice::from_raw_parts(mapped.pData as *const u8, row_pitch * IMAGE_HEIGHT as usize)
    };
    let mut incorrect = 0u32;
    for y in 0..IMAGE_HEIGHT as usize {
        let row = &bytes[y * row_pitch..];
        for x in 0..IMAGE_WIDTH as usize {
            if row[x * 4..x * 4 + 4] != DRAW_COLOR {
                incorrect += 1;
            }
        }
    }
    ctx_unmap(ctx, staging.as_ptr() as *mut c_void, 0);
    out.push(&format!(
        "\"index_discard_draws\":{},\"verified_pixels\":{},\"incorrect_pixels\":{},",
        INDEX_TILE_COLS * INDEX_TILE_ROWS,
        IMAGE_WIDTH * IMAGE_HEIGHT,
        incorrect
    ));
    if incorrect != 0 {
        return Err(("index discard pixels", E_FAIL));
    }
    Ok(())
}

fn run_present_loop(
    factory: &ComPtr<IDXGIFactory1>,
    dev: &ComPtr<ID3D11Device>,
    ctx: &ComPtr<ID3D11DeviceContext>,
    sync_interval: UINT,
    out: &mut JsonRunner,
) -> Result<(), (&'static str, HRESULT)> {
    let class_name = to_wide("QemuLightningD3d11Acceptance");
    let title = to_wide("Qemu Lightning D3D11 acceptance");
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
            return Err(("RegisterClass", hresult_from_win32(sys::GetLastError())));
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: WINDOW_WIDTH as i32,
            bottom: WINDOW_HEIGHT as i32,
        };
        sys::AdjustWindowRect(&mut rect, WS_OVERLAPPEDWINDOW, 0);
        let hwnd = sys::CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rect.right - rect.left,
            rect.bottom - rect.top,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ptr::null_mut(),
        );
        if hwnd.is_null() {
            return Err(("CreateWindow", hresult_from_win32(sys::GetLastError())));
        }
        hwnd
    };

    let mut sc_desc = DXGI_SWAP_CHAIN_DESC::default();
    sc_desc.BufferDesc.Width = WINDOW_WIDTH;
    sc_desc.BufferDesc.Height = WINDOW_HEIGHT;
    sc_desc.BufferDesc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    sc_desc.SampleDesc.Count = 1;
    sc_desc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    sc_desc.BufferCount = 1;
    sc_desc.OutputWindow = window;
    sc_desc.Windowed = 1;
    sc_desc.SwapEffect = DXGI_SWAP_EFFECT_DISCARD;
    let swap_chain = factory_create_swap_chain(factory, dev, &mut sc_desc)
        .map_err(|hr| ("CreateSwapChain", hr))?;
    let back_buffer: ComPtr<ID3D11Texture2D> =
        swap_chain_get_buffer(&swap_chain, 0, &IID_ID3D11_TEXTURE2D)
            .map_err(|hr| ("GetBuffer", hr))?;
    let view = dev_create_rtv(dev, &back_buffer)
        .map_err(|hr| ("CreateRenderTargetView(back buffer)", hr))?;

    ctx_om_set_render_targets(ctx, Some(&view));
    let vp = D3D11_VIEWPORT {
        Width: WINDOW_WIDTH as f32,
        Height: WINDOW_HEIGHT as f32,
        MaxDepth: 1.0,
        ..Default::default()
    };
    ctx_rs_set_viewport(ctx, &vp);

    let (mut freq, mut start, mut end) = (
        LARGE_INTEGER::default(),
        LARGE_INTEGER::default(),
        LARGE_INTEGER::default(),
    );
    unsafe {
        sys::QueryPerformanceFrequency(&mut freq);
        sys::QueryPerformanceCounter(&mut start);
    }
    let (mut presented_ok, mut occluded, mut other) = (0u32, 0u32, 0u32);
    for frame in 0..FRAME_COUNT {
        pump_messages();
        ctx_clear_rtv(ctx, &view, &CLEAR_COLOR);
        ctx_draw(ctx, 3, 0);
        let hr = swap_chain_present(&swap_chain, sync_interval, 0);
        if hr == S_OK {
            presented_ok += 1;
        } else if hr == DXGI_STATUS_OCCLUDED {
            occluded += 1;
        } else {
            other += 1;
        }
        if frame == 0 {
            if failed(hr) {
                return Err(("Present(first frame)", hr));
            }
            out.ok("Present(first frame)");
        } else if failed(hr) {
            return Err(("Present", hr));
        }
    }
    wait_for_gpu_event(dev, ctx, 10_000).map_err(|hr| ("GPU completion timeout", hr))?;
    unsafe {
        sys::QueryPerformanceCounter(&mut end);
    }
    let secs = (end.quad_part - start.quad_part) as f64 / (freq.quad_part.max(1) as f64);
    let cps = if secs > 0.0 {
        FRAME_COUNT as f64 / secs
    } else {
        0.0
    };
    out.push(&format!(
        "\"sync_interval\":{sync_interval},\"frames\":{FRAME_COUNT},\"seconds\":{secs:.3},\"present_calls_per_second\":{cps:.1},\"present_ok\":{presented_ok},\"present_occluded\":{occluded},\"present_other_status\":{other},"
    ));
    ctx_om_set_render_targets(ctx, None);
    drop(view);
    drop(back_buffer);
    drop(swap_chain);
    unsafe {
        sys::DestroyWindow(window);
    }
    Ok(())
}

fn main() -> ExitCode {
    ExitCode::from(run())
}
