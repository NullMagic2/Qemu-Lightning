//! Module: lightning.direct3d_bridge.shader_model41_acceptance
//! Purpose: Pure-Rust replacement for `shader_model41_acceptance.cpp`.
//! Created: 2026-12-25
//! Architecture: Compiles and disassembles all 7 SM4.1 (`ps_4_1`) scenarios (`lod`, `gather4`,
//! `sample_info`, `sample_pos` on both resource and rasterizer), verifying both emitted DXBC
//! opcodes and rendered RGBA8 pixels against WARP / Lightning hardware.

use core::ffi::c_void;
use core::ptr;
use std::{env, fs::File, io::Write, process::ExitCode};

use lightning_direct3d_bridge::{
    d3d_common::{
        blob_bytes, ctx_clear_rtv, ctx_clear_state, ctx_copy_resource, ctx_draw, ctx_flush,
        ctx_ia_set_primitive_topology, ctx_map, ctx_om_set_render_targets, ctx_ps_set_samplers,
        ctx_ps_set_shader, ctx_ps_set_shader_resources, ctx_resolve_subresource, ctx_rs_set_state,
        ctx_rs_set_viewport, ctx_unmap, ctx_vs_set_shader, d3d_compile, d3d_disassemble,
        dev_create_pixel_shader, dev_create_rasterizer_state, dev_create_rtv,
        dev_create_sampler_state, dev_create_srv, dev_create_texture2d, dev_create_vertex_shader,
        open_d3d11_device,
    },
    win_ffi::*,
};

const IMAGE_SIDE: u32 = 4;
const MULTISAMPLE_COUNT: u32 = 4;
const COLOR_CHANNELS: usize = 4;
const READBACK_TIMEOUT_MS: u64 = 3000;
const BYTE_TOLERANCE: f32 = 1.1;

#[derive(Clone, Copy, Eq, PartialEq)]
enum InputKind {
    Lod,
    Gather,
    Multisample,
    None,
}

struct Scenario {
    name: &'static str,
    opcode: &'static str,
    source: &'static str,
    input: InputKind,
    multisample_target: bool,
    expected: [[f32; 4]; 4],
}

const LOD_RESULT: [f32; 4] = [0.0, 0.25, 0.0, 1.0];
const GATHER_RESULT: [f32; 4] = [0.5, 0.75, 0.25, 0.0];
const GATHER_OFFSET_RESULT: [f32; 4] = [0.75, 0.5, 0.0, 0.25];
const SAMPLE_COUNT_RESULT: [f32; 4] = [0.5, 0.0, 0.0, 1.0];
const SAMPLE_POSITIONS: [[f32; 4]; 4] = [
    [0.375, 0.125, 0.0, 1.0],
    [0.875, 0.375, 0.0, 1.0],
    [0.125, 0.625, 0.0, 1.0],
    [0.625, 0.875, 0.0, 1.0],
];

const SCENARIOS: &[Scenario] = &[
    Scenario {
        name: "lod-clamped-unclamped",
        opcode: "lod ",
        source: r#"
            Texture2D<float> tex : register(t0);
            SamplerState state : register(s0);
            float4 main(float4 p : SV_Position) : SV_Target {
                float2 uv = p.xy * 0.5;
                return float4(tex.CalculateLevelOfDetail(state, uv) / 4.0,
                    tex.CalculateLevelOfDetailUnclamped(state, uv) / 4.0, 0, 1);
            }"#,
        input: InputKind::Lod,
        multisample_target: false,
        expected: [LOD_RESULT; 4],
    },
    Scenario {
        name: "gather-red-order",
        opcode: "gather4",
        source: r#"
            Texture2D<float> tex : register(t0);
            SamplerState state : register(s0);
            float4 main(float4 p : SV_Position) : SV_Target {
                return tex.Gather(state, float2(0.5, 0.5));
            }"#,
        input: InputKind::Gather,
        multisample_target: false,
        expected: [GATHER_RESULT; 4],
    },
    Scenario {
        name: "gather-texel-offset",
        opcode: "gather4",
        source: r#"
            Texture2D<float> tex : register(t0);
            SamplerState state : register(s0);
            float4 main(float4 p : SV_Position) : SV_Target {
                return tex.Gather(state, float2(0.5, 0.5), int2(1, 0));
            }"#,
        input: InputKind::Gather,
        multisample_target: false,
        expected: [GATHER_OFFSET_RESULT; 4],
    },
    Scenario {
        name: "resource-sample-info",
        opcode: "sample_info",
        source: r#"
            Texture2DMS<float4> tex : register(t0);
            float4 main(float4 p : SV_Position) : SV_Target {
                uint width, height, samples;
                tex.GetDimensions(width, height, samples);
                return float4(float(samples) / 8.0, 0, 0, 1);
            }"#,
        input: InputKind::Multisample,
        multisample_target: false,
        expected: [SAMPLE_COUNT_RESULT; 4],
    },
    Scenario {
        name: "resource-sample-position",
        opcode: "sample_pos",
        source: r#"
            Texture2DMS<float4> tex : register(t0);
            float4 main(float4 p : SV_Position) : SV_Target {
                return float4(tex.GetSamplePosition(uint(p.x) & 3) + 0.5, 0, 1);
            }"#,
        input: InputKind::Multisample,
        multisample_target: false,
        expected: SAMPLE_POSITIONS,
    },
    Scenario {
        name: "rasterizer-sample-info",
        opcode: "sample_info",
        source: r#"
            float4 main(float4 p : SV_Position) : SV_Target {
                return float4(float(GetRenderTargetSampleCount()) / 8.0, 0, 0, 1);
            }"#,
        input: InputKind::None,
        multisample_target: true,
        expected: [SAMPLE_COUNT_RESULT; 4],
    },
    Scenario {
        name: "rasterizer-sample-position",
        opcode: "sample_pos",
        source: r#"
            float4 main(float4 p : SV_Position) : SV_Target {
                return float4(GetRenderTargetSamplePosition(uint(p.x) & 3) + 0.5, 0, 1);
            }"#,
        input: InputKind::None,
        multisample_target: true,
        expected: SAMPLE_POSITIONS,
    },
];

fn compile_checked(
    source: &str,
    profile: &str,
    expected_opcode: Option<&str>,
    emit: &mut dyn FnMut(&str),
) -> Result<ComPtr<ID3DBlob>, HRESULT> {
    let code = match d3d_compile(source, "main", profile, D3DCOMPILE_ENABLE_STRICTNESS) {
        Ok(b) => b,
        Err((hr, errs)) => {
            if let Some(msg) = errs {
                emit(&format!("COMPILER {msg}"));
            }
            emit(&format!("FAIL phase=compile hr={:08x}", hr as u32));
            return Err(hr);
        }
    };
    if let Some(opcode) = expected_opcode {
        let asm = d3d_disassemble(blob_bytes(&code)).inspect_err(|&hr| {
            emit(&format!("FAIL phase=disassemble hr={:08x}", hr as u32));
        })?;
        let found = asm.contains(opcode);
        emit(&format!(
            "BYTECODE profile={profile} opcode={opcode} found={} bytes={}",
            u32::from(found),
            blob_bytes(&code).len()
        ));
        if !found {
            return Err(E_FAIL);
        }
    }
    Ok(code)
}

fn make_input(
    dev: &ComPtr<ID3D11Device>,
    kind: InputKind,
) -> Result<Option<ComPtr<ID3D11ShaderResourceView>>, HRESULT> {
    if kind == InputKind::None {
        return Ok(None);
    }
    let lod_pixels = [0.0f32; (IMAGE_SIDE * IMAGE_SIDE) as usize];
    let gather_pixels = [0.0f32, 0.25, 0.5, 0.75];
    let mut desc = D3D11_TEXTURE2D_DESC {
        Width: IMAGE_SIDE,
        Height: IMAGE_SIDE,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R32_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE,
        ..Default::default()
    };
    let mut data = D3D11_SUBRESOURCE_DATA {
        pSysMem: lod_pixels.as_ptr() as *const c_void,
        SysMemPitch: IMAGE_SIDE * 4,
        SysMemSlicePitch: 0,
    };
    let mut has_init = true;
    match kind {
        InputKind::Gather => {
            desc.Width = 2;
            desc.Height = 2;
            data.pSysMem = gather_pixels.as_ptr() as *const c_void;
            data.SysMemPitch = 2 * 4;
        }
        InputKind::Multisample => {
            desc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
            desc.SampleDesc.Count = MULTISAMPLE_COUNT;
            desc.SampleDesc.Quality = D3D11_STANDARD_MULTISAMPLE_PATTERN;
            has_init = false;
        }
        InputKind::Lod | InputKind::None => {}
    }
    let tex = dev_create_texture2d(dev, &desc, if has_init { Some(&data) } else { None })?;
    let srv = dev_create_srv(dev, &tex)?;
    Ok(Some(srv))
}

fn render_scenario(
    dev: &ComPtr<ID3D11Device>,
    ctx: &ComPtr<ID3D11DeviceContext>,
    scenario: &Scenario,
    code: &ComPtr<ID3DBlob>,
    emit: &mut dyn FnMut(&str),
) -> Result<(), HRESULT> {
    let ps = dev_create_pixel_shader(dev, blob_bytes(code))?;
    let input = make_input(dev, scenario.input)?;
    ctx_ps_set_shader_resources(ctx, 0, input.as_ref().map_or(ptr::null_mut(), ComPtr::as_ptr));
    ctx_ps_set_shader(ctx, ps.as_ptr());

    let mut desc = D3D11_TEXTURE2D_DESC {
        Width: IMAGE_SIDE,
        Height: IMAGE_SIDE,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: if scenario.multisample_target {
                MULTISAMPLE_COUNT
            } else {
                1
            },
            Quality: if scenario.multisample_target {
                D3D11_STANDARD_MULTISAMPLE_PATTERN
            } else {
                0
            },
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET,
        ..Default::default()
    };
    let target = dev_create_texture2d(dev, &desc, None)?;
    let rtv = dev_create_rtv(dev, &target)?;
    ctx_om_set_render_targets(ctx, Some(&rtv));
    ctx_clear_rtv(ctx, &rtv, &[1.0, 0.0, 1.0, 1.0]);
    ctx_draw(ctx, 3, 0);
    ctx_om_set_render_targets(ctx, None);

    desc.SampleDesc.Count = 1;
    desc.SampleDesc.Quality = 0;
    desc.BindFlags = 0;
    let resolved = if scenario.multisample_target {
        let r = dev_create_texture2d(dev, &desc, None)?;
        ctx_resolve_subresource(
            ctx,
            r.as_ptr() as *mut c_void,
            0,
            target.as_ptr() as *mut c_void,
            0,
            desc.Format,
        );
        Some(r)
    } else {
        None
    };
    let read_source = resolved.as_ref().unwrap_or(&target);
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    let staging = dev_create_texture2d(dev, &desc, None)?;
    ctx_copy_resource(
        ctx,
        staging.as_ptr() as *mut c_void,
        read_source.as_ptr() as *mut c_void,
    );
    ctx_flush(ctx);

    let deadline = unsafe { sys::GetTickCount64() } + READBACK_TIMEOUT_MS;
    let mapped = loop {
        match ctx_map(
            ctx,
            staging.as_ptr() as *mut c_void,
            0,
            D3D11_MAP_READ,
            D3D11_MAP_FLAG_DO_NOT_WAIT,
        ) {
            Ok(m) => break m,
            Err(hr) if hr == DXGI_ERROR_WAS_STILL_DRAWING && unsafe { sys::GetTickCount64() } < deadline => {
                unsafe { sys::Sleep(1) };
            }
            Err(hr) => return Err(hr),
        }
    };
    let row_pitch = mapped.RowPitch as usize;
    if mapped.pData.is_null() || row_pitch < (IMAGE_SIDE as usize) * COLOR_CHANNELS {
        ctx_unmap(ctx, staging.as_ptr() as *mut c_void, 0);
        return Err(E_FAIL);
    }
    let bytes = unsafe {
        core::slice::from_raw_parts(mapped.pData as *const u8, row_pitch * IMAGE_SIDE as usize)
    };
    let mut mismatches = 0u32;
    for y in 0..IMAGE_SIDE as usize {
        let row = &bytes[y * row_pitch..];
        for x in 0..IMAGE_SIDE as usize {
            for ch in 0..COLOR_CHANNELS {
                let expected = scenario.expected[x][ch] * 255.0;
                if (row[x * COLOR_CHANNELS + ch] as f32 - expected).abs() > BYTE_TOLERANCE {
                    mismatches += 1;
                }
            }
        }
    }
    ctx_unmap(ctx, staging.as_ptr() as *mut c_void, 0);
    emit(&format!(
        "PIXELS scenario={} channels={} mismatches={mismatches}",
        scenario.name,
        IMAGE_SIDE * IMAGE_SIDE * COLOR_CHANNELS as u32
    ));
    if mismatches != 0 { Err(E_FAIL) } else { Ok(()) }
}

fn run() -> u8 {
    let warp = env::args().any(|a| a == "--warp");
    let mut log = File::create(if warp {
        "C:\\Users\\Public\\QemuLightning-sm41-warp.txt"
    } else {
        "C:\\Users\\Public\\QemuLightning-sm41-hardware.txt"
    })
    .ok();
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
            emit(&format!("FAIL phase=device hr={:08x}", hr as u32));
            emit("DONE failures=1");
            return 1;
        }
    };

    unsafe {
        let module = sys::GetModuleHandleW(to_wide("QemuLightningD3D10.dll").as_ptr());
        if !module.is_null() {
            let mut path = [0u16; 260];
            if sys::GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as DWORD) > 0 {
                emit(&format!("UMD path={}", from_wide_nul(&path)));
            }
        }
    }

    let vs_src = r#"
        float4 main(uint id : SV_VertexID) : SV_Position {
            float2 uv = float2((id << 1) & 2, id & 2);
            return float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
        }"#;
    let vs_blob = match compile_checked(vs_src, "vs_4_0", None, &mut emit) {
        Ok(b) => b,
        Err(_) => {
            emit("DONE failures=1");
            return 1;
        }
    };
    let vs = match dev_create_vertex_shader(&device, blob_bytes(&vs_blob)) {
        Ok(s) => s,
        Err(hr) => {
            emit(&format!("FAIL phase=vertex_shader hr={:08x}", hr as u32));
            emit("DONE failures=1");
            return 1;
        }
    };
    ctx_vs_set_shader(&context, vs.as_ptr());
    ctx_ia_set_primitive_topology(&context, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    let vp = D3D11_VIEWPORT {
        Width: IMAGE_SIDE as f32,
        Height: IMAGE_SIDE as f32,
        MaxDepth: 1.0,
        ..Default::default()
    };
    ctx_rs_set_viewport(&context, &vp);

    let raster_desc = D3D11_RASTERIZER_DESC {
        FillMode: D3D11_FILL_SOLID,
        CullMode: D3D11_CULL_NONE,
        DepthClipEnable: 1,
        MultisampleEnable: 1,
        ..Default::default()
    };
    let raster = match dev_create_rasterizer_state(&device, &raster_desc) {
        Ok(r) => r,
        Err(hr) => {
            emit(&format!("FAIL phase=rasterizer hr={:08x}", hr as u32));
            emit("DONE failures=1");
            return 1;
        }
    };
    ctx_rs_set_state(&context, raster.as_ptr());

    let sampler_desc = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D11_TEXTURE_ADDRESS_WRAP,
        AddressV: D3D11_TEXTURE_ADDRESS_WRAP,
        AddressW: D3D11_TEXTURE_ADDRESS_WRAP,
        MaxAnisotropy: 1,
        ComparisonFunc: D3D11_COMPARISON_NEVER,
        ..Default::default()
    };
    let sampler = match dev_create_sampler_state(&device, &sampler_desc) {
        Ok(s) => s,
        Err(hr) => {
            emit(&format!("FAIL phase=sampler hr={:08x}", hr as u32));
            emit("DONE failures=1");
            return 1;
        }
    };
    ctx_ps_set_samplers(&context, 0, sampler.as_ptr());

    let mut failures = 0u32;
    for scenario in SCENARIOS {
        emit(&format!("START scenario={} warp={}", scenario.name, u32::from(warp)));
        let res = compile_checked(scenario.source, "ps_4_1", Some(scenario.opcode), &mut emit)
            .and_then(|code| render_scenario(&device, &context, scenario, &code, &mut emit));
        match res {
            Ok(()) => emit(&format!("PASS scenario={}", scenario.name)),
            Err(_) => {
                failures += 1;
                emit(&format!("FAIL scenario={}", scenario.name));
            }
        }
    }
    ctx_clear_state(&context);
    ctx_flush(&context);
    emit(&format!("DONE failures={failures}"));
    u8::from(failures != 0)
}

fn main() -> ExitCode {
    ExitCode::from(run())
}
