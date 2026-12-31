//! Module: lightning.direct3d12_umd.live_qualification
//! Purpose: Live Windows 11 + Venus GPU D3D12 qualification runner (`QemuLightningD3D12Qual`).
//! Created: 2026-12-27
//! Architecture: Self-contained zero-WARP public `d3d12.dll` + `dxgi.dll` qualification suite
//! using direct COM vtable FFI with zero external Windows crate dependencies. Verifies:
//!   1. Hardware adapter enumeration (`0x1234:0x11F1`, rejecting WARP/software), optional
//!      D3D12 Debug Layer (`--debug-layer`), `D3D12CreateDevice(..., FL 11_0)`, and
//!      `CheckFeatureSupport` (`D3D12_OPTIONS`, `SHADER_MODEL`, `ARCHITECTURE`).
//!   2. HelloCompute: embedded SM 5.1 compute shader DXBC, root UAV, `Dispatch`, readback,
//!      `ID3D12Fence` wait, and exact output verification.
//!   3. HelloTriangle: embedded SM 5.1 VS + PS DXBC, `R8G8B8A8_UNORM` RTV, `ClearRenderTargetView`,
//!      `DrawInstanced(3, 1, 0, 0)`, `CopyTextureRegion` readback, fence wait, and pixel checks.
//!   4. HelloTexture: 16x16 `R8G8B8A8_UNORM` 4-quadrant pattern uploaded via `CopyTextureRegion`
//!      (`UPLOAD -> DEFAULT`), copied GPU-side (`DEFAULT -> DEFAULT`) with resource barriers,
//!      downloaded to `READBACK`, and verified byte-for-byte.
//!   5. Multi-list mixed `ExecuteCommandLists(2, ...)` and DXGI Flip-Model Swapchain
//!      (`IDXGIFactory4::CreateSwapChainForHwnd`, `DXGI_SWAP_EFFECT_FLIP_DISCARD`, 2 buffers,
//!      `Present(1, 0)` + fence wait).
//!   6. Human-readable output + structured JSON qualification report (`--json <path>`) with
//!      per-test pass/fail, `HRESULT`, adapter info, highest shader model, and `testing_credit`.

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

pub const LIGHTNING_VENDOR_ID: u32 = 0x1234;
pub const LIGHTNING_DEVICE_ID: u32 = 0x11F1;
pub const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 2;

pub const COMPUTE_THREAD_GROUP_X: u32 = 4;
pub const COMPUTE_DISPATCH_GROUPS_X: u32 = 4;
pub const COMPUTE_ELEMENT_COUNT: usize =
    (COMPUTE_THREAD_GROUP_X * COMPUTE_DISPATCH_GROUPS_X) as usize;
pub const COMPUTE_BASE_MAGIC: u32 = 0x1337_0000;
pub const COMPUTE_STRIDE_ADD: u32 = 0x11;

pub const TRIANGLE_WIDTH: u32 = 64;
pub const TRIANGLE_HEIGHT: u32 = 64;
pub const TRIANGLE_CLEAR_RGBA: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
pub const TRIANGLE_CLEAR_U8: [u8; 4] = [0, 0, 255, 255];
pub const TRIANGLE_FILL_RGBA: [f32; 4] = [1.0, 0.25, 0.0, 1.0];
pub const TRIANGLE_FILL_U8: [u8; 4] = [255, 64, 0, 255];

pub const TEXTURE_WIDTH: u32 = 16;
pub const TEXTURE_HEIGHT: u32 = 16;

pub const TEST_ADAPTER_AND_DEVICE: &str = "adapter_and_device";
pub const TEST_FEATURE_SUPPORT: &str = "feature_support";
pub const TEST_HELLO_COMPUTE: &str = "hello_compute";
pub const TEST_HELLO_TRIANGLE: &str = "hello_triangle";
pub const TEST_HELLO_TEXTURE: &str = "hello_texture";
pub const TEST_MULTI_LIST_EXECUTE: &str = "multi_list_execute";
pub const TEST_DXGI_FLIP_SWAPCHAIN: &str = "dxgi_flip_swapchain";

// ---------------------------------------------------------------------------
// CLI & Adapter Helpers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CliOptions {
    pub debug_layer: bool,
    pub visible_window: bool,
    pub json_path: Option<PathBuf>,
    pub show_help: bool,
}

pub fn parse_cli_args<I, S>(args: I) -> Result<CliOptions, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut opts = CliOptions::default();
    let mut iter = args.into_iter();
    let _program = iter.next();
    while let Some(arg) = iter.next() {
        match arg.as_ref() {
            "--debug-layer" => opts.debug_layer = true,
            "--visible-window" => opts.visible_window = true,
            "--json" => {
                let path = iter
                    .next()
                    .ok_or_else(|| "--json requires an output file path".to_string())?;
                opts.json_path = Some(PathBuf::from(path.as_ref()));
            }
            "-h" | "--help" => opts.show_help = true,
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(opts)
}

pub fn is_lightning_hardware_adapter(
    vendor_id: u32,
    device_id: u32,
    flags: u32,
    description: &str,
) -> bool {
    if (flags & DXGI_ADAPTER_FLAG_SOFTWARE) != 0 {
        return false;
    }
    (vendor_id == LIGHTNING_VENDOR_ID && device_id == LIGHTNING_DEVICE_ID)
        || description.contains("Lightning")
}

pub fn utf16_nul_to_string(wide: &[u16]) -> String {
    let len = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..len])
}

pub fn shader_model_label(sm: u32) -> String {
    match sm {
        0x51 => "5.1".to_string(),
        0x60 => "6.0".to_string(),
        0x61 => "6.1".to_string(),
        0x62 => "6.2".to_string(),
        0x63 => "6.3".to_string(),
        0x64 => "6.4".to_string(),
        0x65 => "6.5".to_string(),
        0x66 => "6.6".to_string(),
        0x67 => "6.7".to_string(),
        0x68 => "6.8".to_string(),
        other => format!("0x{other:02x}"),
    }
}

// ---------------------------------------------------------------------------
// Portable DXBC Container + Modified MD5 Checksum + SM 5.1 Shader Builders
// ---------------------------------------------------------------------------

pub const DXBC_FOURCC: [u8; 4] = *b"DXBC";
pub const DXBC_HEADER_BYTES: usize = 32;

const MD5_S: [u32; 64] = [
    7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9,
    14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15,
    21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
];

const MD5_K: [u32; 64] = [
    0xd76a_a478, 0xe8c7_b756, 0x2420_70db, 0xc1bd_ceee, 0xf57c_0faf, 0x4787_c62a, 0xa830_4613,
    0xfd46_9501, 0x6980_98d8, 0x8b44_f7af, 0xffff_5bb1, 0x895c_d7be, 0x6b90_1122, 0xfd98_7193,
    0xa679_438e, 0x49b4_0821, 0xf61e_2562, 0xc040_b340, 0x265e_5a51, 0xe9b6_c7aa, 0xd62f_105d,
    0x0244_1453, 0xd8a1_e681, 0xe7d3_fbc8, 0x21e1_cde6, 0xc337_07d6, 0xf4d5_0d87, 0x455a_14ed,
    0xa9e3_e905, 0xfcef_a3f8, 0x676f_02d9, 0x8d2a_4c8a, 0xfffa_3942, 0x8771_f681, 0x6d9d_6122,
    0xfde5_380c, 0xa4be_ea44, 0x4bde_cfa9, 0xf6bb_4b60, 0xbebf_bc70, 0x289b_7ec6, 0xeaa1_27fa,
    0xd4ef_3085, 0x0488_1d05, 0xd9d4_d039, 0xe6db_99e5, 0x1fa2_7cf8, 0xc4ac_5665, 0xf429_2244,
    0x432a_ff97, 0xab94_23a7, 0xfc93_a039, 0x655b_59c3, 0x8f0c_cc92, 0xffef_f47d, 0x8584_5dd1,
    0x6fa8_7e4f, 0xfe2c_e6e0, 0xa301_4314, 0x4e08_11a1, 0xf753_7e82, 0xbd3a_f235, 0x2ad7_d2bb,
    0xeb86_d391,
];

fn md5_transform(state: &mut [u32; 4], block: &[u8; 64]) {
    let mut m = [0u32; 16];
    for (i, chunk) in block.chunks_exact(4).enumerate() {
        m[i] = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
    }

    let (mut a, mut b, mut c, mut d) = (state[0], state[1], state[2], state[3]);
    for i in 0..64 {
        let (f, g) = match i {
            0..=15 => ((b & c) | ((!b) & d), i),
            16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
            32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
            _ => (c ^ (b | (!d)), (7 * i) % 16),
        };
        let temp = d;
        d = c;
        c = b;
        b = b.wrapping_add(
            a.wrapping_add(f)
                .wrapping_add(MD5_K[i])
                .wrapping_add(m[g])
                .rotate_left(MD5_S[i]),
        );
        a = temp;
    }

    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
}

/// Computes Microsoft's modified MD5 checksum over `&dxbc[20..]`.
///
/// Matches `CalculateDXBCChecksum` from DirectXShaderCompiler / D3D12 runtime validation.
pub fn compute_dxbc_checksum(payload_after_hash: &[u8]) -> [u8; 16] {
    let mut state: [u32; 4] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    let size = payload_after_hash.len();
    let num_bits = (size as u32).wrapping_mul(8);
    let full_chunks = size & !0x3F;

    for chunk in payload_after_hash[..full_chunks].chunks_exact(64) {
        let mut block = [0u8; 64];
        block.copy_from_slice(chunk);
        md5_transform(&mut state, &block);
    }

    let last = &payload_after_hash[full_chunks..];
    let last_len = last.len();
    if last_len >= 56 {
        let mut block1 = [0u8; 64];
        block1[..last_len].copy_from_slice(last);
        block1[last_len] = 0x80;
        md5_transform(&mut state, &block1);

        let mut block2 = [0u8; 64];
        block2[0..4].copy_from_slice(&num_bits.to_le_bytes());
        block2[60..64].copy_from_slice(&((num_bits >> 2) | 1).to_le_bytes());
        md5_transform(&mut state, &block2);
    } else {
        let mut block = [0u8; 64];
        block[0..4].copy_from_slice(&num_bits.to_le_bytes());
        block[4..4 + last_len].copy_from_slice(last);
        block[4 + last_len] = 0x80;
        block[60..64].copy_from_slice(&((num_bits >> 2) | 1).to_le_bytes());
        md5_transform(&mut state, &block);
    }

    let mut digest = [0u8; 16];
    for (i, word) in state.iter().enumerate() {
        digest[i * 4..(i + 1) * 4].copy_from_slice(&word.to_le_bytes());
    }
    digest
}

pub fn verify_dxbc_container(bytes: &[u8]) -> Result<Vec<([u8; 4], usize)>, String> {
    if bytes.len() < DXBC_HEADER_BYTES {
        return Err("DXBC container smaller than 32-byte header".into());
    }
    if bytes[0..4] != DXBC_FOURCC {
        return Err("invalid DXBC magic".into());
    }
    let expected = compute_dxbc_checksum(&bytes[20..]);
    if bytes[4..20] != expected {
        return Err("DXBC MD5 checksum mismatch".into());
    }
    let version = u32::from_le_bytes(bytes[20..24].try_into().unwrap());
    if version != 1 {
        return Err(format!("unexpected DXBC container version {version}"));
    }
    let total_size = u32::from_le_bytes(bytes[24..28].try_into().unwrap()) as usize;
    if total_size != bytes.len() || total_size % 4 != 0 {
        return Err(format!(
            "DXBC total_size mismatch: header={total_size}, actual={}",
            bytes.len()
        ));
    }
    let chunk_count = u32::from_le_bytes(bytes[28..32].try_into().unwrap()) as usize;
    let table_end = DXBC_HEADER_BYTES + chunk_count * 4;
    if table_end > bytes.len() {
        return Err("DXBC chunk offset table exceeds container".into());
    }
    let mut chunks = Vec::with_capacity(chunk_count);
    for i in 0..chunk_count {
        let off = u32::from_le_bytes(
            bytes[DXBC_HEADER_BYTES + i * 4..DXBC_HEADER_BYTES + (i + 1) * 4]
                .try_into()
                .unwrap(),
        ) as usize;
        if off + 8 > bytes.len() {
            return Err(format!("chunk {i} header out of bounds"));
        }
        let fourcc: [u8; 4] = bytes[off..off + 4].try_into().unwrap();
        let size = u32::from_le_bytes(bytes[off + 4..off + 8].try_into().unwrap()) as usize;
        if off + 8 + size > bytes.len() {
            return Err(format!("chunk {i} payload out of bounds"));
        }
        chunks.push((fourcc, size));
    }
    Ok(chunks)
}

#[cfg(test)]
const OP_RET: u32 = 0x3E;

/// Builds a valid SM 5.1 Compute Shader (`cs_5_1`) DXBC container:
/// ```hlsl
/// RWByteAddressBuffer outBuf : register(u0, space0);
/// [numthreads(4, 1, 1)]
/// void main(uint3 dtid : SV_DispatchThreadID) {
///     uint idx = dtid.x;
///     outBuf.Store(idx * 4u, 0x13370000u + idx * 0x11u);
/// }
/// ```
fn decode_b64(input: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u32;
    for b in input.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' | b' ' => continue,
            _ => continue,
        };
        buf = (buf << 6) | (v as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    out
}

pub fn build_hello_compute_dxbc() -> Vec<u8> {
    // Compiled with Microsoft HLSL Shader Compiler 10.1 (D3DCompiler_47.dll, cs_5_1):
    // RWByteAddressBuffer outBuf : register(u0);
    // [numthreads(4, 1, 1)] void main(uint3 dtid : SV_DispatchThreadID) {
    //     uint idx = dtid.x; outBuf.Store(idx * 4u, 0x13370000u + idx * 0x11u);
    // }
    decode_b64(
        "RFhCQxIuIRGoxqw8k02rOkw8Rl4BAAAANAIAAAUAAAA0AAAA0AAAAOAAAADwAAAAmAEAAFJERUaUAAAAAAAAAAAAAAABAAAAPAAAAAEFU0MABQAAawAAABMTRCU8AAAAGAAAACgAAAAoAAAAJAAAAAwAAAAAAAAAZAAAAAgAAAAGAAAAAQAAAAAAAAAAAAAAAQAAAAAAAAAAAAAAAAAAAG91dEJ1ZgBNaWNyb3NvZnQgKFIpIEhMU0wgU2hhZGVyIENvbXBpbGVyIDEwLjEAq0lTR04IAAAAAAAAAAgAAABPU0dOCAAAAAAAAAAIAAAAU0hFWKAAAABRAAUAKAAAAGoIAAGdAAAGRu4xAAAAAAAAAAAAAAAAAAAAAABfAAACEgACAGgAAAIBAAAAmwAABAQAAAABAAAAAQAAACkAAAYSABAAAAAAAAoAAgABQAAAAgAAACMAAAgiABAAAAAAAAoAAgABQAAAEQAAAAFAAAAAADcTpgAACBLgIQAAAAAAAAAAAAoAEAAAAAAAGgAQAAAAAAA+AAABU1RBVJQAAAAEAAAAAQAAAAAAAAABAAAAAAAAAAIAAAAAAAAAAQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABAAAA",
    )
}

/// Builds a valid SM 5.0 Vertex Shader (`vs_5_0`) DXBC container generating a centered triangle
/// purely from `SV_VertexID` (zero vertex buffers required):
/// - vid 0 -> (-0.5, -0.5, 0.0, 1.0)
/// - vid 1 -> ( 0.0,  0.5, 0.0, 1.0)
/// - vid 2 -> ( 0.5, -0.5, 0.0, 1.0)
pub fn build_hello_triangle_vs_dxbc() -> Vec<u8> {
    // Compiled with Microsoft HLSL Shader Compiler 10.1 (D3DCompiler_47.dll, vs_5_0).
    decode_b64(
        "RFhCQ8qIEGngh/OXbXljIa1rQAMBAAAAjAIAAAUAAAA0AAAAoAAAANQAAAAIAQAA8AEAAFJERUZkAAAAAAAAAAAAAAAAAAAAPAAAAAAF/v8AAQAAPAAAAFJEMTE8AAAAGAAAACAAAAAoAAAAJAAAAAwAAAAAAAAATWljcm9zb2Z0IChSKSBITFNMIFNoYWRlciBDb21waWxlciAxMC4xAElTR04sAAAAAQAAAAgAAAAgAAAAAAAAAAYAAAABAAAAAAAAAAEBAABTVl9WZXJ0ZXhJRABPU0dOLAAAAAEAAAAIAAAAIAAAAAAAAAABAAAAAwAAAAAAAAAPAAAAU1ZfUG9zaXRpb24AU0hFWOAAAABQAAEAOAAAAGoIAAFgAAAEEhAQAAAAAAAGAAAAZwAABPIgEAAAAAAAAQAAAGgAAAIBAAAAIAAABxIAEAAAAAAAChAQAAAAAAABQAAAAQAAADcAAA8yABAAAAAAAAYAEAAAAAAAAkAAAAAAAAAAAAA/AAAAAAAAAAACQAAAAAAAPwAAAL8AAAAAAAAAADcAAAwyIBAAAAAAAAYQEAAAAAAARgAQAAAAAAACQAAAAAAAvwAAAL8AAAAAAAAAADYAAAjCIBAAAAAAAAJAAAAAAAAAAAAAAAAAAAAAAIA/PgAAAVNUQVSUAAAABQAAAAEAAAAAAAAAAgAAAAAAAAABAAAAAAAAAAEAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAEAAAACAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==",
    )
}

/// Builds a valid SM 5.0 Pixel Shader (`ps_5_0`) DXBC container outputting
/// `TRIANGLE_FILL_RGBA` (`(1.0, 0.25, 0.0, 1.0)`) to `SV_Target0`.
pub fn build_hello_triangle_ps_dxbc() -> Vec<u8> {
    // Compiled with Microsoft HLSL Shader Compiler 10.1 (D3DCompiler_47.dll, ps_5_0).
    decode_b64(
        "RFhCQxC/ISlsk43h9ESSAIWfOQUBAAAAxAEAAAUAAAA0AAAAoAAAALAAAADkAAAAKAEAAFJERUZkAAAAAAAAAAAAAAAAAAAAPAAAAAAF//8AAQAAPAAAAFJEMTE8AAAAGAAAACAAAAAoAAAAJAAAAAwAAAAAAAAATWljcm9zb2Z0IChSKSBITFNMIFNoYWRlciBDb21waWxlciAxMC4xAElTR04IAAAAAAAAAAgAAABPU0dOLAAAAAEAAAAIAAAAIAAAAAAAAAAAAAAAAwAAAAAAAAAPAAAAU1ZfVGFyZ2V0AKurU0hFWDwAAABQAAAADwAAAGoIAAFlAAAD8iAQAAAAAAA2AAAI8iAQAAAAAAACQAAAAACAPwAAgD4AAAAAAACAPz4AAAFTVEFUlAAAAAIAAAAAAAAAAAAAAAEAAAAAAAAAAAAAAAAAAAABAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
    )
}

// ---------------------------------------------------------------------------
// Verification Logic (Compute Output & Triangle Readback)
// ---------------------------------------------------------------------------

pub fn expected_compute_value(index: usize) -> u32 {
    COMPUTE_BASE_MAGIC.wrapping_add((index as u32).wrapping_mul(COMPUTE_STRIDE_ADD))
}

pub fn verify_compute_output(words: &[u32]) -> Result<(), String> {
    if words.len() < COMPUTE_ELEMENT_COUNT {
        return Err(format!(
            "compute readback too short: got {} words, expected {COMPUTE_ELEMENT_COUNT}",
            words.len()
        ));
    }
    for (i, &actual) in words.iter().take(COMPUTE_ELEMENT_COUNT).enumerate() {
        let expected = expected_compute_value(i);
        if actual != expected {
            return Err(format!(
                "compute output mismatch at index {i}: expected 0x{expected:08x}, got 0x{actual:08x}"
            ));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TriangleReadbackStats {
    pub clear_pixel_count: usize,
    pub triangle_pixel_count: usize,
    pub center_rgba: [u8; 4],
    pub corner_rgba: [u8; 4],
}

fn rgba_within_tolerance(actual: [u8; 4], expected: [u8; 4], tol: u8) -> bool {
    actual
        .iter()
        .zip(expected.iter())
        .all(|(&a, &e)| a.abs_diff(e) <= tol)
}

pub fn verify_triangle_readback(
    buffer: &[u8],
    width: u32,
    height: u32,
    row_pitch: usize,
) -> Result<TriangleReadbackStats, String> {
    let w = width as usize;
    let h = height as usize;
    if w < 8 || h < 8 {
        return Err("render target dimensions too small for triangle verification".into());
    }
    if row_pitch < w * 4 {
        return Err(format!(
            "row_pitch {row_pitch} smaller than width*4 ({})",
            w * 4
        ));
    }
    let required_bytes = (h - 1) * row_pitch + w * 4;
    if buffer.len() < required_bytes {
        return Err(format!(
            "readback buffer too small: got {} bytes, need {required_bytes}",
            buffer.len()
        ));
    }

    let pixel_at = |x: usize, y: usize| -> [u8; 4] {
        let off = y * row_pitch + x * 4;
        [
            buffer[off],
            buffer[off + 1],
            buffer[off + 2],
            buffer[off + 3],
        ]
    };

    let center_rgba = pixel_at(w / 2, h / 2);
    let corner_rgba = pixel_at(2, 2);
    let corner_br = pixel_at(w - 3, h - 3);

    if !rgba_within_tolerance(corner_rgba, TRIANGLE_CLEAR_U8, 2) {
        return Err(format!(
            "background clear pixel (2,2) mismatch: expected {:?}, got {:?}",
            TRIANGLE_CLEAR_U8, corner_rgba
        ));
    }
    if !rgba_within_tolerance(corner_br, TRIANGLE_CLEAR_U8, 2) {
        return Err(format!(
            "background clear pixel ({},{}) mismatch: expected {:?}, got {:?}",
            w - 3,
            h - 3,
            TRIANGLE_CLEAR_U8,
            corner_br
        ));
    }
    if !rgba_within_tolerance(center_rgba, TRIANGLE_FILL_U8, 2) {
        return Err(format!(
            "triangle center pixel ({},{}) mismatch: expected {:?}, got {:?}",
            w / 2,
            h / 2,
            TRIANGLE_FILL_U8,
            center_rgba
        ));
    }

    let mut clear_pixel_count = 0usize;
    let mut triangle_pixel_count = 0usize;
    for y in 0..h {
        for x in 0..w {
            let px = pixel_at(x, y);
            if rgba_within_tolerance(px, TRIANGLE_FILL_U8, 2) {
                triangle_pixel_count += 1;
            } else if rgba_within_tolerance(px, TRIANGLE_CLEAR_U8, 2) {
                clear_pixel_count += 1;
            }
        }
    }

    if triangle_pixel_count == 0 {
        return Err("no triangle pixels detected in readback".into());
    }
    if clear_pixel_count == 0 {
        return Err("no background clear pixels detected in readback".into());
    }

    Ok(TriangleReadbackStats {
        clear_pixel_count,
        triangle_pixel_count,
        center_rgba,
        corner_rgba,
    })
}

pub fn expected_texture_rgba(x: u32, y: u32) -> [u8; 4] {
    match (x < TEXTURE_WIDTH / 2, y < TEXTURE_HEIGHT / 2) {
        (true, true) => [0xE0, 0x20, 0x20, 0xFF],
        (false, true) => [0x20, 0xE0, 0x20, 0xFF],
        (true, false) => [0x20, 0x20, 0xE0, 0xFF],
        (false, false) => [0xF0, 0xD0, 0x10, 0xFF],
    }
}

pub fn fill_hello_texture_upload(dst: &mut [u8], width: u32, height: u32, row_pitch: usize) {
    for y in 0..height as usize {
        for x in 0..width as usize {
            let off = y * row_pitch + x * 4;
            dst[off..off + 4].copy_from_slice(&expected_texture_rgba(x as u32, y as u32));
        }
    }
}

pub fn verify_hello_texture_readback(
    data: &[u8],
    width: u32,
    height: u32,
    row_pitch: usize,
) -> Result<usize, String> {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || row_pitch < w * 4 {
        return Err("invalid texture readback dimensions".into());
    }
    let required = (h - 1) * row_pitch + w * 4;
    if data.len() < required {
        return Err(format!(
            "texture readback buffer too small: {} < {required}",
            data.len()
        ));
    }
    for y in 0..h {
        for x in 0..w {
            let off = y * row_pitch + x * 4;
            let got = [data[off], data[off + 1], data[off + 2], data[off + 3]];
            let exp = expected_texture_rgba(x as u32, y as u32);
            if got != exp {
                return Err(format!(
                    "texel ({x},{y}) mismatch: expected {exp:?}, got {got:?}"
                ));
            }
        }
    }
    Ok(w * h)
}

// ---------------------------------------------------------------------------
// Structured Qualification Report & JSON Serialization
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterReport {
    pub name: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub luid_high: u32,
    pub luid_low: u32,
    pub dedicated_video_memory_mb: u64,
    pub umd_file_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeatureSupportReport {
    pub highest_shader_model: u32,
    pub resource_binding_tier: u32,
    pub resource_heap_tier: u32,
    pub tiled_resources_tier: u32,
    pub uma: bool,
    pub tile_based_renderer: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestResult {
    pub name: &'static str,
    pub passed: bool,
    pub hresult: u32,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QualificationReport {
    pub debug_layer_requested: bool,
    pub debug_layer_enabled: bool,
    pub adapter: Option<AdapterReport>,
    pub feature_support: Option<FeatureSupportReport>,
    pub tests: Vec<TestResult>,
}

pub fn compute_testing_credit(tests: &[TestResult]) -> u32 {
    let mut credit = 0u32;
    for t in tests {
        if !t.passed {
            continue;
        }
        credit += match t.name {
            TEST_ADAPTER_AND_DEVICE => 15,
            TEST_FEATURE_SUPPORT => 10,
            TEST_HELLO_COMPUTE => 20,
            TEST_HELLO_TRIANGLE => 20,
            TEST_HELLO_TEXTURE => 10,
            TEST_MULTI_LIST_EXECUTE => 10,
            TEST_DXGI_FLIP_SWAPCHAIN => 15,
            _ => 0,
        };
    }
    credit.min(100)
}

fn json_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 2);
    out.push('"');
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl QualificationReport {
    pub fn passed_count(&self) -> usize {
        self.tests.iter().filter(|t| t.passed).count()
    }

    pub fn testing_credit(&self) -> u32 {
        compute_testing_credit(&self.tests)
    }

    pub fn all_passed(&self) -> bool {
        !self.tests.is_empty() && self.tests.iter().all(|t| t.passed)
    }

    pub fn to_json(&self) -> String {
        let mut s = String::new();
        s.push_str("{\n");
        s.push_str("  \"suite\": \"QemuLightningD3D12Qual\",\n");
        let _ = writeln!(
            s,
            "  \"debug_layer_requested\": {},",
            self.debug_layer_requested
        );
        let _ = writeln!(
            s,
            "  \"debug_layer_enabled\": {},",
            self.debug_layer_enabled
        );
        if let Some(a) = &self.adapter {
            s.push_str("  \"adapter\": {\n");
            let _ = writeln!(s, "    \"name\": {},", json_escape(&a.name));
            let _ = writeln!(s, "    \"vendor_id\": \"0x{:04x}\",", a.vendor_id);
            let _ = writeln!(s, "    \"device_id\": \"0x{:04x}\",", a.device_id);
            let _ = writeln!(
                s,
                "    \"luid\": \"{:08x}:{:08x}\",",
                a.luid_high, a.luid_low
            );
            let _ = writeln!(
                s,
                "    \"dedicated_video_memory_mb\": {},",
                a.dedicated_video_memory_mb
            );
            let _ = writeln!(s, "    \"umd_file_name\": {}", json_escape(&a.umd_file_name));
            s.push_str("  },\n");
        } else {
            s.push_str("  \"adapter\": null,\n");
        }
        if let Some(f) = &self.feature_support {
            s.push_str("  \"feature_support\": {\n");
            let _ = writeln!(
                s,
                "    \"highest_shader_model\": {},",
                json_escape(&shader_model_label(f.highest_shader_model))
            );
            let _ = writeln!(
                s,
                "    \"highest_shader_model_code\": \"0x{:02x}\",",
                f.highest_shader_model
            );
            let _ = writeln!(
                s,
                "    \"resource_binding_tier\": {},",
                f.resource_binding_tier
            );
            let _ = writeln!(s, "    \"resource_heap_tier\": {},", f.resource_heap_tier);
            let _ = writeln!(
                s,
                "    \"tiled_resources_tier\": {},",
                f.tiled_resources_tier
            );
            let _ = writeln!(s, "    \"uma\": {},", f.uma);
            let _ = writeln!(s, "    \"tile_based_renderer\": {}", f.tile_based_renderer);
            s.push_str("  },\n");
        } else {
            s.push_str("  \"feature_support\": null,\n");
        }
        let _ = writeln!(s, "  \"passed_count\": {},", self.passed_count());
        let _ = writeln!(s, "  \"total_count\": {},", self.tests.len());
        let _ = writeln!(s, "  \"testing_credit\": {},", self.testing_credit());
        s.push_str("  \"tests\": [\n");
        for (idx, t) in self.tests.iter().enumerate() {
            s.push_str("    {\n");
            let _ = writeln!(s, "      \"name\": {},", json_escape(t.name));
            let _ = writeln!(s, "      \"passed\": {},", t.passed);
            let _ = writeln!(s, "      \"hresult\": \"0x{:08x}\",", t.hresult);
            let _ = writeln!(s, "      \"detail\": {}", json_escape(&t.detail));
            if idx + 1 == self.tests.len() {
                s.push_str("    }\n");
            } else {
                s.push_str("    },\n");
            }
        }
        s.push_str("  ]\n");
        s.push_str("}\n");
        s
    }
}

// ---------------------------------------------------------------------------
// Live Windows D3D12 + DXGI Qualification Execution
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;
    use std::ptr;

    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
    const DXGI_ERROR_NOT_FOUND: i32 = 0x887A_0002u32 as i32;
    const D3D_FEATURE_LEVEL_11_0: u32 = 0xB000;
    const KMTQAITYPE_UMDRIVERNAME: u32 = 1;
    const KMTUMDVERSION_DX12: u32 = 4;
    const INFINITE: u32 = 0xFFFF_FFFF;
    const WAIT_OBJECT_0: u32 = 0;

    // D3D12 enum constants
    const D3D12_COMMAND_LIST_TYPE_DIRECT: u32 = 0;
    const D3D12_COMMAND_QUEUE_FLAG_NONE: u32 = 0;
    const D3D12_DESCRIPTOR_HEAP_TYPE_RTV: u32 = 2;
    const D3D12_DESCRIPTOR_HEAP_FLAG_NONE: u32 = 0;
    const D3D12_HEAP_TYPE_DEFAULT: u32 = 1;
    const D3D12_HEAP_TYPE_UPLOAD: u32 = 2;
    const D3D12_HEAP_TYPE_READBACK: u32 = 3;
    const D3D12_HEAP_FLAG_NONE: u32 = 0;
    const D3D12_RESOURCE_DIMENSION_BUFFER: u32 = 1;
    const D3D12_RESOURCE_DIMENSION_TEXTURE2D: u32 = 3;
    const D3D12_TEXTURE_LAYOUT_UNKNOWN: u32 = 0;
    const D3D12_TEXTURE_LAYOUT_ROW_MAJOR: u32 = 1;
    const D3D12_RESOURCE_FLAG_NONE: u32 = 0;
    const D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET: u32 = 0x1;
    const D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS: u32 = 0x4;
    const D3D12_RESOURCE_STATE_RENDER_TARGET: u32 = 0x4;
    const D3D12_RESOURCE_STATE_UNORDERED_ACCESS: u32 = 0x8;
    const D3D12_RESOURCE_STATE_COPY_DEST: u32 = 0x400;
    const D3D12_RESOURCE_STATE_COPY_SOURCE: u32 = 0x800;
    const D3D12_RESOURCE_STATE_GENERIC_READ: u32 = 0xAC3;
    const D3D12_RESOURCE_BARRIER_TYPE_TRANSITION: u32 = 0;
    const D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES: u32 = 0xFFFF_FFFF;
    const D3D12_ROOT_PARAMETER_TYPE_UAV: u32 = 4;
    const D3D12_SHADER_VISIBILITY_ALL: u32 = 0;
    const D3D_ROOT_SIGNATURE_VERSION_1: u32 = 1;
    const D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE: u32 = 3;
    const D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST: u32 = 4;
    const D3D12_FILL_MODE_SOLID: u32 = 3;
    const D3D12_CULL_MODE_NONE: u32 = 1;
    const D3D12_COLOR_WRITE_ENABLE_ALL: u8 = 0xF;
    const D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX: u32 = 0;
    const D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT: u32 = 1;
    const D3D12_FEATURE_D3D12_OPTIONS: u32 = 0;
    const D3D12_FEATURE_ARCHITECTURE: u32 = 1;
    const D3D12_FEATURE_SHADER_MODEL: u32 = 7;

    // DXGI constants
    const DXGI_FORMAT_UNKNOWN: u32 = 0;
    const DXGI_FORMAT_R8G8B8A8_UNORM: u32 = 28;
    const DXGI_USAGE_RENDER_TARGET_OUTPUT: u32 = 0x20;
    const DXGI_SCALING_STRETCH: u32 = 0;
    const DXGI_SWAP_EFFECT_FLIP_DISCARD: u32 = 4;
    const DXGI_ALPHA_MODE_UNSPECIFIED: u32 = 0;

    // Win32 window constants
    const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
    const WS_VISIBLE: u32 = 0x1000_0000;
    const CW_USEDEFAULT: i32 = 0x8000_0000u32 as i32;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    const IID_ID3D12_DEBUG: Guid = Guid {
        data1: 0x3444_88b7,
        data2: 0x6846,
        data3: 0x474b,
        data4: [0xb9, 0x89, 0xf0, 0x27, 0x44, 0x82, 0x45, 0xe0],
    };
    const IID_IDXGI_FACTORY4: Guid = Guid {
        data1: 0x1bc6_ea02,
        data2: 0xef36,
        data3: 0x464f,
        data4: [0xbf, 0x0c, 0x21, 0xca, 0x39, 0xe5, 0x16, 0x8a],
    };
    const IID_ID3D12_DEVICE: Guid = Guid {
        data1: 0x1898_19f1,
        data2: 0x1db6,
        data3: 0x4b57,
        data4: [0xbe, 0x54, 0x18, 0x21, 0x33, 0x9b, 0x85, 0xf7],
    };
    const IID_ID3D12_COMMAND_QUEUE: Guid = Guid {
        data1: 0x0ec8_70a6,
        data2: 0x5d7e,
        data3: 0x4c22,
        data4: [0x8c, 0xfc, 0x5b, 0xaa, 0xe0, 0x76, 0x16, 0xed],
    };
    const IID_ID3D12_COMMAND_ALLOCATOR: Guid = Guid {
        data1: 0x6102_dee4,
        data2: 0xaf59,
        data3: 0x4b09,
        data4: [0xb9, 0x99, 0xb4, 0x4d, 0x73, 0xf0, 0x9b, 0x24],
    };
    const IID_ID3D12_GRAPHICS_COMMAND_LIST: Guid = Guid {
        data1: 0x5b16_0d0f,
        data2: 0xac1b,
        data3: 0x4185,
        data4: [0x8b, 0xa8, 0xb3, 0xae, 0x42, 0xa5, 0xa4, 0x55],
    };
    const IID_ID3D12_FENCE: Guid = Guid {
        data1: 0x0a75_3dcf,
        data2: 0xc4d8,
        data3: 0x4b91,
        data4: [0xad, 0xf6, 0xbe, 0x5a, 0x60, 0xd9, 0x5a, 0x76],
    };
    const IID_ID3D12_ROOT_SIGNATURE: Guid = Guid {
        data1: 0xc54a_6b66,
        data2: 0x72df,
        data3: 0x4ee8,
        data4: [0x8b, 0xe5, 0xa9, 0x46, 0xa1, 0x42, 0x92, 0x14],
    };
    const IID_ID3D12_PIPELINE_STATE: Guid = Guid {
        data1: 0x765a_30f3,
        data2: 0xf624,
        data3: 0x4c6f,
        data4: [0xa8, 0x28, 0xac, 0xe9, 0x48, 0x62, 0x24, 0x45],
    };
    const IID_ID3D12_RESOURCE: Guid = Guid {
        data1: 0x6964_42be,
        data2: 0xa72e,
        data3: 0x4059,
        data4: [0xbc, 0x79, 0x5b, 0x5c, 0x98, 0x04, 0x0f, 0xad],
    };
    const IID_ID3D12_DESCRIPTOR_HEAP: Guid = Guid {
        data1: 0x8efb_471d,
        data2: 0x616c,
        data3: 0x4f49,
        data4: [0x90, 0xf7, 0x12, 0x7b, 0xb7, 0x63, 0xfa, 0x51],
    };

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Luid {
        low_part: u32,
        high_part: i32,
    }

    #[repr(C)]
    struct DxgiAdapterDesc1 {
        description: [u16; 128],
        vendor_id: u32,
        device_id: u32,
        sub_sys_id: u32,
        revision: u32,
        dedicated_video_memory: usize,
        dedicated_system_memory: usize,
        shared_system_memory: usize,
        adapter_luid: Luid,
        flags: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct DxgiSampleDesc {
        count: u32,
        quality: u32,
    }

    #[repr(C)]
    struct DxgiSwapChainDesc1 {
        width: u32,
        height: u32,
        format: u32,
        stereo: i32,
        sample_desc: DxgiSampleDesc,
        buffer_usage: u32,
        buffer_count: u32,
        scaling: u32,
        swap_effect: u32,
        alpha_mode: u32,
        flags: u32,
    }

    #[repr(C)]
    struct D3dkmtOpenAdapterFromLuid {
        adapter_luid: Luid,
        h_adapter: u32,
    }

    #[repr(C)]
    struct D3dkmtUmdFilenameInfo {
        version: u32,
        umd_file_name: [u16; 260],
    }

    #[repr(C)]
    struct D3dkmtQueryAdapterInfo {
        h_adapter: u32,
        query_type: u32,
        private_driver_data: *mut c_void,
        private_driver_data_size: u32,
    }

    #[repr(C)]
    struct D3dkmtCloseAdapter {
        h_adapter: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct D3d12FeatureDataOptions {
        double_precision_float_shader_ops: i32,
        output_merger_logic_op: i32,
        min_precision_support: u32,
        tiled_resources_tier: u32,
        resource_binding_tier: u32,
        ps_specified_stencil_ref_supported: i32,
        typed_uav_load_additional_formats: i32,
        rovs_supported: i32,
        conservative_rasterization_tier: u32,
        max_gpu_va_bits_per_resource: u32,
        standard_swizzle_64kb_supported: i32,
        cross_node_sharing_tier: u32,
        cross_adapter_row_major_texture_supported: i32,
        vp_and_rt_array_index_without_gs_emulation: i32,
        resource_heap_tier: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct D3d12FeatureDataArchitecture {
        node_index: u32,
        tile_based_renderer: i32,
        uma: i32,
        cache_coherent_uma: i32,
    }

    #[repr(C)]
    struct D3d12FeatureDataShaderModel {
        highest_shader_model: u32,
    }

    #[repr(C)]
    struct D3d12CommandQueueDesc {
        queue_type: u32,
        priority: i32,
        flags: u32,
        node_mask: u32,
    }

    #[repr(C)]
    struct D3d12DescriptorHeapDesc {
        heap_type: u32,
        num_descriptors: u32,
        flags: u32,
        node_mask: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct D3d12CpuDescriptorHandle {
        ptr: usize,
    }

    #[repr(C)]
    struct D3d12HeapProperties {
        heap_type: u32,
        cpu_page_property: u32,
        memory_pool_preference: u32,
        creation_node_mask: u32,
        visible_node_mask: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct D3d12ResourceDesc {
        dimension: u32,
        alignment: u64,
        width: u64,
        height: u32,
        depth_or_array_size: u16,
        mip_levels: u16,
        format: u32,
        sample_desc: DxgiSampleDesc,
        layout: u32,
        flags: u32,
    }

    #[repr(C)]
    struct D3d12Range {
        begin: usize,
        end: usize,
    }

    #[repr(C)]
    struct D3d12ResourceBarrierTransition {
        barrier_type: u32,
        flags: u32,
        resource: *mut c_void,
        subresource: u32,
        state_before: u32,
        state_after: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct D3d12ShaderBytecode {
        bytecode: *const c_void,
        bytecode_length: usize,
    }

    #[repr(C)]
    struct D3d12RootParameterUav {
        parameter_type: u32,
        _pad0: u32,
        shader_register: u32,
        register_space: u32,
        _pad_union: [u32; 2],
        shader_visibility: u32,
        _pad1: u32,
    }

    #[repr(C)]
    struct D3d12RootSignatureDesc {
        num_parameters: u32,
        _pad0: u32,
        parameters: *const D3d12RootParameterUav,
        num_static_samplers: u32,
        _pad1: u32,
        static_samplers: *const c_void,
        flags: u32,
        _pad2: u32,
    }

    #[repr(C)]
    struct D3d12CachedPipelineState {
        cached_blob: *const c_void,
        cached_blob_size_in_bytes: usize,
    }

    #[repr(C)]
    struct D3d12ComputePipelineStateDesc {
        root_signature: *mut c_void,
        cs: D3d12ShaderBytecode,
        node_mask: u32,
        cached_pso: D3d12CachedPipelineState,
        flags: u32,
    }

    #[repr(C)]
    struct D3d12StreamOutputDesc {
        so_declaration: *const c_void,
        num_entries: u32,
        buffer_strides: *const u32,
        num_strides: u32,
        rasterized_stream: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct D3d12RenderTargetBlendDesc {
        blend_enable: i32,
        logic_op_enable: i32,
        src_blend: u32,
        dest_blend: u32,
        blend_op: u32,
        src_blend_alpha: u32,
        dest_blend_alpha: u32,
        blend_op_alpha: u32,
        logic_op: u32,
        render_target_write_mask: u8,
        _pad: [u8; 3],
    }

    #[repr(C)]
    struct D3d12BlendDesc {
        alpha_to_coverage_enable: i32,
        independent_blend_enable: i32,
        render_target: [D3d12RenderTargetBlendDesc; 8],
    }

    #[repr(C)]
    struct D3d12RasterizerDesc {
        fill_mode: u32,
        cull_mode: u32,
        front_counter_clockwise: i32,
        depth_bias: i32,
        depth_bias_clamp: f32,
        slope_scaled_depth_bias: f32,
        depth_clip_enable: i32,
        multisample_enable: i32,
        antialiased_line_enable: i32,
        forced_sample_count: u32,
        conservative_raster: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct D3d12DepthStencilOpDesc {
        stencil_fail_op: u32,
        stencil_depth_fail_op: u32,
        stencil_pass_op: u32,
        stencil_func: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct D3d12DepthStencilDesc {
        depth_enable: i32,
        depth_write_mask: u32,
        depth_func: u32,
        stencil_enable: i32,
        stencil_read_mask: u8,
        stencil_write_mask: u8,
        front_face: D3d12DepthStencilOpDesc,
        back_face: D3d12DepthStencilOpDesc,
    }

    #[repr(C)]
    struct D3d12InputLayoutDesc {
        input_element_descs: *const c_void,
        num_elements: u32,
    }

    #[repr(C)]
    struct D3d12GraphicsPipelineStateDesc {
        root_signature: *mut c_void,
        vs: D3d12ShaderBytecode,
        ps: D3d12ShaderBytecode,
        ds: D3d12ShaderBytecode,
        hs: D3d12ShaderBytecode,
        gs: D3d12ShaderBytecode,
        stream_output: D3d12StreamOutputDesc,
        blend_state: D3d12BlendDesc,
        sample_mask: u32,
        rasterizer_state: D3d12RasterizerDesc,
        depth_stencil_state: D3d12DepthStencilDesc,
        input_layout: D3d12InputLayoutDesc,
        ib_strip_cut_value: u32,
        primitive_topology_type: u32,
        num_render_targets: u32,
        rtv_formats: [u32; 8],
        dsv_format: u32,
        sample_desc: DxgiSampleDesc,
        node_mask: u32,
        cached_pso: D3d12CachedPipelineState,
        flags: u32,
    }

    #[repr(C)]
    struct D3d12Viewport {
        top_left_x: f32,
        top_left_y: f32,
        width: f32,
        height: f32,
        min_depth: f32,
        max_depth: f32,
    }

    #[repr(C)]
    struct D3d12Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct D3d12SubresourceFootprint {
        format: u32,
        width: u32,
        height: u32,
        depth: u32,
        row_pitch: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct D3d12PlacedSubresourceFootprint {
        offset: u64,
        footprint: D3d12SubresourceFootprint,
    }

    #[repr(C)]
    union D3d12TextureCopyLocationUnion {
        placed_footprint: D3d12PlacedSubresourceFootprint,
        subresource_index: u32,
    }

    #[repr(C)]
    struct D3d12TextureCopyLocation {
        resource: *mut c_void,
        copy_type: u32,
        u: D3d12TextureCopyLocationUnion,
    }

    #[repr(C)]
    struct WndClassExW {
        cb_size: u32,
        style: u32,
        lpfn_wnd_proc: unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: *mut c_void,
        h_icon: *mut c_void,
        h_cursor: *mut c_void,
        hbr_background: *mut c_void,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
        h_icon_sm: *mut c_void,
    }

    // Compile-time x64 ABI layout verification
    const _: () = {
        assert!(size_of::<D3d12FeatureDataOptions>() == 60);
        assert!(size_of::<D3d12FeatureDataArchitecture>() == 16);
        assert!(size_of::<D3d12FeatureDataShaderModel>() == 4);
        assert!(size_of::<D3d12ResourceDesc>() == 56);
        assert!(size_of::<D3d12ResourceBarrierTransition>() == 32);
        assert!(size_of::<D3d12RootParameterUav>() == 32);
        assert!(size_of::<D3d12RootSignatureDesc>() == 40);
        assert!(size_of::<D3d12TextureCopyLocation>() == 48);
        assert!(size_of::<DxgiSwapChainDesc1>() == 48);
        assert!(size_of::<D3d12RenderTargetBlendDesc>() == 40);
        assert!(size_of::<D3d12BlendDesc>() == 328);
        assert!(size_of::<D3d12RasterizerDesc>() == 44);
        assert!(size_of::<D3d12DepthStencilDesc>() == 52);
    };

    unsafe extern "system" {
        fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
        fn FreeLibrary(module: *mut c_void) -> i32;
        fn CreateEventW(
            attrs: *mut c_void,
            manual_reset: i32,
            initial_state: i32,
            name: *const u16,
        ) -> *mut c_void;
        fn WaitForSingleObject(handle: *mut c_void, millis: u32) -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn GetModuleHandleW(module_name: *const u16) -> *mut c_void;
    }

    fn load_sys32(name: &str) -> *mut c_void {
        let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        unsafe { LoadLibraryExW(wide.as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) }
    }

    unsafe fn vtbl(obj: *mut c_void) -> *const *const c_void {
        unsafe { *(obj as *const *const *const c_void) }
    }

    unsafe fn com_release(obj: *mut c_void) {
        if obj.is_null() {
            return;
        }
        let release: unsafe extern "system" fn(*mut c_void) -> u32 =
            unsafe { core::mem::transmute(*vtbl(obj).add(2)) };
        unsafe { release(obj) };
    }

    struct ComPtr(*mut c_void);

    impl ComPtr {
        fn null() -> Self {
            Self(ptr::null_mut())
        }
        fn as_ptr(&self) -> *mut c_void {
            self.0
        }
        fn as_mut_ptr(&mut self) -> *mut *mut c_void {
            &mut self.0
        }
        fn is_null(&self) -> bool {
            self.0.is_null()
        }
    }

    impl Drop for ComPtr {
        fn drop(&mut self) {
            unsafe { com_release(self.0) };
        }
    }

    fn query_umd_filename(luid: Luid) -> String {
        let module = load_sys32("gdi32.dll");
        if module.is_null() {
            return String::new();
        }
        let open_p = unsafe { GetProcAddress(module, b"D3DKMTOpenAdapterFromLuid\0".as_ptr()) };
        let query_p = unsafe { GetProcAddress(module, b"D3DKMTQueryAdapterInfo\0".as_ptr()) };
        let close_p = unsafe { GetProcAddress(module, b"D3DKMTCloseAdapter\0".as_ptr()) };
        if open_p.is_null() || query_p.is_null() || close_p.is_null() {
            unsafe { FreeLibrary(module) };
            return String::new();
        }
        type OpenFn = unsafe extern "system" fn(*mut D3dkmtOpenAdapterFromLuid) -> i32;
        type QueryFn = unsafe extern "system" fn(*mut D3dkmtQueryAdapterInfo) -> i32;
        type CloseFn = unsafe extern "system" fn(*const D3dkmtCloseAdapter) -> i32;
        let open: OpenFn = unsafe { core::mem::transmute(open_p) };
        let query: QueryFn = unsafe { core::mem::transmute(query_p) };
        let close: CloseFn = unsafe { core::mem::transmute(close_p) };

        let mut args = D3dkmtOpenAdapterFromLuid {
            adapter_luid: luid,
            h_adapter: 0,
        };
        let mut result = String::new();
        if unsafe { open(&mut args) } >= 0 {
            let mut filename = D3dkmtUmdFilenameInfo {
                version: KMTUMDVERSION_DX12,
                umd_file_name: [0; 260],
            };
            let mut info = D3dkmtQueryAdapterInfo {
                h_adapter: args.h_adapter,
                query_type: KMTQAITYPE_UMDRIVERNAME,
                private_driver_data: (&mut filename as *mut D3dkmtUmdFilenameInfo).cast(),
                private_driver_data_size: size_of::<D3dkmtUmdFilenameInfo>() as u32,
            };
            if unsafe { query(&mut info) } >= 0 {
                result = utf16_nul_to_string(&filename.umd_file_name);
            }
            let end = D3dkmtCloseAdapter {
                h_adapter: args.h_adapter,
            };
            unsafe { close(&end) };
        }
        unsafe { FreeLibrary(module) };
        result
    }

    // D3D12 COM method wrappers
    unsafe fn device_create_command_queue(
        device: *mut c_void,
        desc: &D3d12CommandQueueDesc,
    ) -> Result<ComPtr, i32> {
        type F = unsafe extern "system" fn(
            *mut c_void,
            *const D3d12CommandQueueDesc,
            *const Guid,
            *mut *mut c_void,
        ) -> i32;
        let f: F = unsafe { core::mem::transmute(*vtbl(device).add(8)) };
        let mut out = ComPtr::null();
        let hr = unsafe { f(device, desc, &IID_ID3D12_COMMAND_QUEUE, out.as_mut_ptr()) };
        if hr < 0 || out.is_null() {
            Err(hr)
        } else {
            Ok(out)
        }
    }

    unsafe fn device_create_command_allocator(
        device: *mut c_void,
        list_type: u32,
    ) -> Result<ComPtr, i32> {
        type F = unsafe extern "system" fn(
            *mut c_void,
            u32,
            *const Guid,
            *mut *mut c_void,
        ) -> i32;
        let f: F = unsafe { core::mem::transmute(*vtbl(device).add(9)) };
        let mut out = ComPtr::null();
        let hr = unsafe {
            f(
                device,
                list_type,
                &IID_ID3D12_COMMAND_ALLOCATOR,
                out.as_mut_ptr(),
            )
        };
        if hr < 0 || out.is_null() {
            Err(hr)
        } else {
            Ok(out)
        }
    }

    unsafe fn device_create_graphics_pso(
        device: *mut c_void,
        desc: &D3d12GraphicsPipelineStateDesc,
    ) -> Result<ComPtr, i32> {
        type F = unsafe extern "system" fn(
            *mut c_void,
            *const D3d12GraphicsPipelineStateDesc,
            *const Guid,
            *mut *mut c_void,
        ) -> i32;
        let f: F = unsafe { core::mem::transmute(*vtbl(device).add(10)) };
        let mut out = ComPtr::null();
        let hr = unsafe { f(device, desc, &IID_ID3D12_PIPELINE_STATE, out.as_mut_ptr()) };
        if hr < 0 || out.is_null() {
            Err(hr)
        } else {
            Ok(out)
        }
    }

    unsafe fn device_create_compute_pso(
        device: *mut c_void,
        desc: &D3d12ComputePipelineStateDesc,
    ) -> Result<ComPtr, i32> {
        type F = unsafe extern "system" fn(
            *mut c_void,
            *const D3d12ComputePipelineStateDesc,
            *const Guid,
            *mut *mut c_void,
        ) -> i32;
        let f: F = unsafe { core::mem::transmute(*vtbl(device).add(11)) };
        let mut out = ComPtr::null();
        let hr = unsafe { f(device, desc, &IID_ID3D12_PIPELINE_STATE, out.as_mut_ptr()) };
        if hr < 0 || out.is_null() {
            Err(hr)
        } else {
            Ok(out)
        }
    }

    unsafe fn device_create_command_list(
        device: *mut c_void,
        list_type: u32,
        allocator: *mut c_void,
        initial_pso: *mut c_void,
    ) -> Result<ComPtr, i32> {
        type F = unsafe extern "system" fn(
            *mut c_void,
            u32,
            u32,
            *mut c_void,
            *mut c_void,
            *const Guid,
            *mut *mut c_void,
        ) -> i32;
        let f: F = unsafe { core::mem::transmute(*vtbl(device).add(12)) };
        let mut out = ComPtr::null();
        let hr = unsafe {
            f(
                device,
                0,
                list_type,
                allocator,
                initial_pso,
                &IID_ID3D12_GRAPHICS_COMMAND_LIST,
                out.as_mut_ptr(),
            )
        };
        if hr < 0 || out.is_null() {
            Err(hr)
        } else {
            Ok(out)
        }
    }

    unsafe fn device_check_feature_support<T>(
        device: *mut c_void,
        feature: u32,
        data: &mut T,
    ) -> i32 {
        type F = unsafe extern "system" fn(*mut c_void, u32, *mut c_void, u32) -> i32;
        let f: F = unsafe { core::mem::transmute(*vtbl(device).add(13)) };
        unsafe { f(device, feature, (data as *mut T).cast(), size_of::<T>() as u32) }
    }

    unsafe fn device_create_descriptor_heap(
        device: *mut c_void,
        desc: &D3d12DescriptorHeapDesc,
    ) -> Result<ComPtr, i32> {
        type F = unsafe extern "system" fn(
            *mut c_void,
            *const D3d12DescriptorHeapDesc,
            *const Guid,
            *mut *mut c_void,
        ) -> i32;
        let f: F = unsafe { core::mem::transmute(*vtbl(device).add(14)) };
        let mut out = ComPtr::null();
        let hr = unsafe { f(device, desc, &IID_ID3D12_DESCRIPTOR_HEAP, out.as_mut_ptr()) };
        if hr < 0 || out.is_null() {
            Err(hr)
        } else {
            Ok(out)
        }
    }

    unsafe fn device_create_root_signature(
        device: *mut c_void,
        blob_ptr: *const c_void,
        blob_len: usize,
    ) -> Result<ComPtr, i32> {
        type F = unsafe extern "system" fn(
            *mut c_void,
            u32,
            *const c_void,
            usize,
            *const Guid,
            *mut *mut c_void,
        ) -> i32;
        let f: F = unsafe { core::mem::transmute(*vtbl(device).add(16)) };
        let mut out = ComPtr::null();
        let hr = unsafe {
            f(
                device,
                0,
                blob_ptr,
                blob_len,
                &IID_ID3D12_ROOT_SIGNATURE,
                out.as_mut_ptr(),
            )
        };
        if hr < 0 || out.is_null() {
            Err(hr)
        } else {
            Ok(out)
        }
    }

    unsafe fn device_create_rtv(
        device: *mut c_void,
        resource: *mut c_void,
        dest: D3d12CpuDescriptorHandle,
    ) {
        type F =
            unsafe extern "system" fn(*mut c_void, *mut c_void, *const c_void, D3d12CpuDescriptorHandle);
        let f: F = unsafe { core::mem::transmute(*vtbl(device).add(20)) };
        unsafe { f(device, resource, ptr::null(), dest) };
    }

    unsafe fn device_create_committed_resource(
        device: *mut c_void,
        heap_type: u32,
        desc: &D3d12ResourceDesc,
        initial_state: u32,
    ) -> Result<ComPtr, i32> {
        type F = unsafe extern "system" fn(
            *mut c_void,
            *const D3d12HeapProperties,
            u32,
            *const D3d12ResourceDesc,
            u32,
            *const c_void,
            *const Guid,
            *mut *mut c_void,
        ) -> i32;
        let f: F = unsafe { core::mem::transmute(*vtbl(device).add(27)) };
        let heap = D3d12HeapProperties {
            heap_type,
            cpu_page_property: 0,
            memory_pool_preference: 0,
            creation_node_mask: 1,
            visible_node_mask: 1,
        };
        let mut out = ComPtr::null();
        let hr = unsafe {
            f(
                device,
                &heap,
                D3D12_HEAP_FLAG_NONE,
                desc,
                initial_state,
                ptr::null(),
                &IID_ID3D12_RESOURCE,
                out.as_mut_ptr(),
            )
        };
        if hr < 0 || out.is_null() {
            Err(hr)
        } else {
            Ok(out)
        }
    }

    unsafe fn device_create_fence(device: *mut c_void, initial_value: u64) -> Result<ComPtr, i32> {
        type F = unsafe extern "system" fn(
            *mut c_void,
            u64,
            u32,
            *const Guid,
            *mut *mut c_void,
        ) -> i32;
        let f: F = unsafe { core::mem::transmute(*vtbl(device).add(36)) };
        let mut out = ComPtr::null();
        let hr = unsafe { f(device, initial_value, 0, &IID_ID3D12_FENCE, out.as_mut_ptr()) };
        if hr < 0 || out.is_null() {
            Err(hr)
        } else {
            Ok(out)
        }
    }

    unsafe fn device_get_copyable_footprints(
        device: *mut c_void,
        desc: &D3d12ResourceDesc,
    ) -> (D3d12PlacedSubresourceFootprint, u64) {
        type F = unsafe extern "system" fn(
            *mut c_void,
            *const D3d12ResourceDesc,
            u32,
            u32,
            u64,
            *mut D3d12PlacedSubresourceFootprint,
            *mut u32,
            *mut u64,
            *mut u64,
        );
        let f: F = unsafe { core::mem::transmute(*vtbl(device).add(38)) };
        let mut layout = D3d12PlacedSubresourceFootprint::default();
        let mut num_rows = 0u32;
        let mut row_size = 0u64;
        let mut total_bytes = 0u64;
        unsafe {
            f(
                device,
                desc,
                0,
                1,
                0,
                &mut layout,
                &mut num_rows,
                &mut row_size,
                &mut total_bytes,
            );
        }
        (layout, total_bytes)
    }

    unsafe fn heap_cpu_start(heap: *mut c_void) -> D3d12CpuDescriptorHandle {
        // MSVC x64 C++ COM ABI: hidden out-pointer in RDX for struct return values.
        type F = unsafe extern "system" fn(
            *mut c_void,
            *mut D3d12CpuDescriptorHandle,
        ) -> *mut D3d12CpuDescriptorHandle;
        let f: F = unsafe { core::mem::transmute(*vtbl(heap).add(9)) };
        let mut handle = D3d12CpuDescriptorHandle::default();
        unsafe { f(heap, &mut handle) };
        handle
    }

    unsafe fn resource_map(
        res: *mut c_void,
        read_range: Option<&D3d12Range>,
    ) -> Result<*mut u8, i32> {
        type F = unsafe extern "system" fn(
            *mut c_void,
            u32,
            *const D3d12Range,
            *mut *mut c_void,
        ) -> i32;
        let f: F = unsafe { core::mem::transmute(*vtbl(res).add(8)) };
        let mut ptr_out: *mut c_void = ptr::null_mut();
        let range_ptr = read_range.map_or(ptr::null(), |r| r as *const D3d12Range);
        let hr = unsafe { f(res, 0, range_ptr, &mut ptr_out) };
        if hr < 0 || ptr_out.is_null() {
            Err(hr)
        } else {
            Ok(ptr_out.cast())
        }
    }

    unsafe fn resource_unmap(res: *mut c_void) {
        type F = unsafe extern "system" fn(*mut c_void, u32, *const D3d12Range);
        let f: F = unsafe { core::mem::transmute(*vtbl(res).add(9)) };
        let empty = D3d12Range { begin: 0, end: 0 };
        unsafe { f(res, 0, &empty) };
    }

    unsafe fn resource_gpu_va(res: *mut c_void) -> u64 {
        type F = unsafe extern "system" fn(*mut c_void) -> u64;
        let f: F = unsafe { core::mem::transmute(*vtbl(res).add(11)) };
        unsafe { f(res) }
    }

    unsafe fn queue_execute(queue: *mut c_void, lists: &[*mut c_void]) {
        type F = unsafe extern "system" fn(*mut c_void, u32, *const *mut c_void);
        let f: F = unsafe { core::mem::transmute(*vtbl(queue).add(10)) };
        unsafe { f(queue, lists.len() as u32, lists.as_ptr()) };
    }

    unsafe fn queue_signal_and_wait(
        queue: *mut c_void,
        fence: *mut c_void,
        value: u64,
    ) -> Result<(), i32> {
        type SignalFn = unsafe extern "system" fn(*mut c_void, *mut c_void, u64) -> i32;
        type CompletedFn = unsafe extern "system" fn(*mut c_void) -> u64;
        type SetEventFn = unsafe extern "system" fn(*mut c_void, u64, *mut c_void) -> i32;

        let signal: SignalFn = unsafe { core::mem::transmute(*vtbl(queue).add(14)) };
        let completed: CompletedFn = unsafe { core::mem::transmute(*vtbl(fence).add(8)) };
        let set_event: SetEventFn = unsafe { core::mem::transmute(*vtbl(fence).add(9)) };

        let hr = unsafe { signal(queue, fence, value) };
        if hr < 0 {
            return Err(hr);
        }
        if unsafe { completed(fence) } >= value {
            return Ok(());
        }
        let event = unsafe { CreateEventW(ptr::null_mut(), 0, 0, ptr::null()) };
        if event.is_null() {
            return Err(0x8000_4005u32 as i32);
        }
        let hr = unsafe { set_event(fence, value, event) };
        if hr < 0 {
            unsafe { CloseHandle(event) };
            return Err(hr);
        }
        let wait = unsafe { WaitForSingleObject(event, INFINITE) };
        unsafe { CloseHandle(event) };
        if wait != WAIT_OBJECT_0 {
            return Err(0x8000_4005u32 as i32);
        }
        Ok(())
    }

    unsafe fn cmd_close(list: *mut c_void) -> i32 {
        type F = unsafe extern "system" fn(*mut c_void) -> i32;
        let f: F = unsafe { core::mem::transmute(*vtbl(list).add(9)) };
        unsafe { f(list) }
    }

    unsafe fn cmd_draw_instanced(
        list: *mut c_void,
        vertex_count: u32,
        instance_count: u32,
        start_vertex: u32,
        start_instance: u32,
    ) {
        type F = unsafe extern "system" fn(*mut c_void, u32, u32, u32, u32);
        let f: F = unsafe { core::mem::transmute(*vtbl(list).add(12)) };
        unsafe { f(list, vertex_count, instance_count, start_vertex, start_instance) };
    }

    unsafe fn cmd_dispatch(list: *mut c_void, x: u32, y: u32, z: u32) {
        type F = unsafe extern "system" fn(*mut c_void, u32, u32, u32);
        let f: F = unsafe { core::mem::transmute(*vtbl(list).add(14)) };
        unsafe { f(list, x, y, z) };
    }

    unsafe fn cmd_copy_buffer_region(
        list: *mut c_void,
        dst: *mut c_void,
        dst_off: u64,
        src: *mut c_void,
        src_off: u64,
        num_bytes: u64,
    ) {
        type F =
            unsafe extern "system" fn(*mut c_void, *mut c_void, u64, *mut c_void, u64, u64);
        let f: F = unsafe { core::mem::transmute(*vtbl(list).add(15)) };
        unsafe { f(list, dst, dst_off, src, src_off, num_bytes) };
    }

    unsafe fn cmd_copy_texture_region(
        list: *mut c_void,
        dst: &D3d12TextureCopyLocation,
        src: &D3d12TextureCopyLocation,
    ) {
        type F = unsafe extern "system" fn(
            *mut c_void,
            *const D3d12TextureCopyLocation,
            u32,
            u32,
            u32,
            *const D3d12TextureCopyLocation,
            *const c_void,
        );
        let f: F = unsafe { core::mem::transmute(*vtbl(list).add(16)) };
        unsafe { f(list, dst, 0, 0, 0, src, ptr::null()) };
    }

    unsafe fn cmd_ia_set_primitive_topology(list: *mut c_void, topo: u32) {
        type F = unsafe extern "system" fn(*mut c_void, u32);
        let f: F = unsafe { core::mem::transmute(*vtbl(list).add(20)) };
        unsafe { f(list, topo) };
    }

    unsafe fn cmd_rs_set_viewports(list: *mut c_void, vp: &D3d12Viewport) {
        type F = unsafe extern "system" fn(*mut c_void, u32, *const D3d12Viewport);
        let f: F = unsafe { core::mem::transmute(*vtbl(list).add(21)) };
        unsafe { f(list, 1, vp) };
    }

    unsafe fn cmd_rs_set_scissor_rects(list: *mut c_void, rect: &D3d12Rect) {
        type F = unsafe extern "system" fn(*mut c_void, u32, *const D3d12Rect);
        let f: F = unsafe { core::mem::transmute(*vtbl(list).add(22)) };
        unsafe { f(list, 1, rect) };
    }

    unsafe fn cmd_set_pso(list: *mut c_void, pso: *mut c_void) {
        type F = unsafe extern "system" fn(*mut c_void, *mut c_void);
        let f: F = unsafe { core::mem::transmute(*vtbl(list).add(25)) };
        unsafe { f(list, pso) };
    }

    unsafe fn cmd_transition(
        list: *mut c_void,
        resource: *mut c_void,
        before: u32,
        after: u32,
    ) {
        type F =
            unsafe extern "system" fn(*mut c_void, u32, *const D3d12ResourceBarrierTransition);
        let f: F = unsafe { core::mem::transmute(*vtbl(list).add(26)) };
        let barrier = D3d12ResourceBarrierTransition {
            barrier_type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            flags: 0,
            resource,
            subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
            state_before: before,
            state_after: after,
        };
        unsafe { f(list, 1, &barrier) };
    }

    unsafe fn cmd_set_compute_root_sig(list: *mut c_void, rs: *mut c_void) {
        type F = unsafe extern "system" fn(*mut c_void, *mut c_void);
        let f: F = unsafe { core::mem::transmute(*vtbl(list).add(29)) };
        unsafe { f(list, rs) };
    }

    unsafe fn cmd_set_graphics_root_sig(list: *mut c_void, rs: *mut c_void) {
        type F = unsafe extern "system" fn(*mut c_void, *mut c_void);
        let f: F = unsafe { core::mem::transmute(*vtbl(list).add(30)) };
        unsafe { f(list, rs) };
    }

    unsafe fn cmd_set_compute_root_uav(list: *mut c_void, idx: u32, gpu_va: u64) {
        type F = unsafe extern "system" fn(*mut c_void, u32, u64);
        let f: F = unsafe { core::mem::transmute(*vtbl(list).add(41)) };
        unsafe { f(list, idx, gpu_va) };
    }

    unsafe fn cmd_om_set_render_targets(list: *mut c_void, rtv: &D3d12CpuDescriptorHandle) {
        type F = unsafe extern "system" fn(
            *mut c_void,
            u32,
            *const D3d12CpuDescriptorHandle,
            i32,
            *const D3d12CpuDescriptorHandle,
        );
        let f: F = unsafe { core::mem::transmute(*vtbl(list).add(46)) };
        unsafe { f(list, 1, rtv, 0, ptr::null()) };
    }

    unsafe fn cmd_clear_rtv(
        list: *mut c_void,
        rtv: D3d12CpuDescriptorHandle,
        rgba: &[f32; 4],
    ) {
        type F = unsafe extern "system" fn(
            *mut c_void,
            D3d12CpuDescriptorHandle,
            *const f32,
            u32,
            *const D3d12Rect,
        );
        let f: F = unsafe { core::mem::transmute(*vtbl(list).add(48)) };
        unsafe { f(list, rtv, rgba.as_ptr(), 0, ptr::null()) };
    }

    unsafe fn blob_bytes(blob: *mut c_void) -> (*const c_void, usize) {
        type PtrFn = unsafe extern "system" fn(*mut c_void) -> *mut c_void;
        type SizeFn = unsafe extern "system" fn(*mut c_void) -> usize;
        let get_ptr: PtrFn = unsafe { core::mem::transmute(*vtbl(blob).add(3)) };
        let get_size: SizeFn = unsafe { core::mem::transmute(*vtbl(blob).add(4)) };
        unsafe { (get_ptr(blob), get_size(blob)) }
    }

    fn buffer_desc(size: u64, flags: u32) -> D3d12ResourceDesc {
        D3d12ResourceDesc {
            dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            alignment: 0,
            width: size,
            height: 1,
            depth_or_array_size: 1,
            mip_levels: 1,
            format: DXGI_FORMAT_UNKNOWN,
            sample_desc: DxgiSampleDesc {
                count: 1,
                quality: 0,
            },
            layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            flags,
        }
    }

    fn texture2d_rtv_desc(width: u32, height: u32) -> D3d12ResourceDesc {
        texture2d_desc(width, height, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)
    }

    fn texture2d_desc(width: u32, height: u32, flags: u32) -> D3d12ResourceDesc {
        D3d12ResourceDesc {
            dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            alignment: 0,
            width: width as u64,
            height,
            depth_or_array_size: 1,
            mip_levels: 1,
            format: DXGI_FORMAT_R8G8B8A8_UNORM,
            sample_desc: DxgiSampleDesc {
                count: 1,
                quality: 0,
            },
            layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            flags,
        }
    }

    type SerializeRootSigFn = unsafe extern "system" fn(
        *const D3d12RootSignatureDesc,
        u32,
        *mut *mut c_void,
        *mut *mut c_void,
    ) -> i32;

    fn run_feature_support(device: *mut c_void) -> (TestResult, Option<FeatureSupportReport>) {
        let mut opts = D3d12FeatureDataOptions::default();
        let hr_opts = unsafe {
            device_check_feature_support(device, D3D12_FEATURE_D3D12_OPTIONS, &mut opts)
        };
        if hr_opts < 0 {
            return (
                TestResult {
                    name: TEST_FEATURE_SUPPORT,
                    passed: false,
                    hresult: hr_opts as u32,
                    detail: format!(
                        "CheckFeatureSupport(D3D12_OPTIONS) failed: 0x{:08x}",
                        hr_opts as u32
                    ),
                },
                None,
            );
        }

        let mut arch = D3d12FeatureDataArchitecture::default();
        let hr_arch = unsafe {
            device_check_feature_support(device, D3D12_FEATURE_ARCHITECTURE, &mut arch)
        };
        if hr_arch < 0 {
            return (
                TestResult {
                    name: TEST_FEATURE_SUPPORT,
                    passed: false,
                    hresult: hr_arch as u32,
                    detail: format!(
                        "CheckFeatureSupport(ARCHITECTURE) failed: 0x{:08x}",
                        hr_arch as u32
                    ),
                },
                None,
            );
        }

        let mut sm = D3d12FeatureDataShaderModel {
            highest_shader_model: 0x62,
        };
        let mut hr_sm = unsafe {
            device_check_feature_support(device, D3D12_FEATURE_SHADER_MODEL, &mut sm)
        };
        if hr_sm < 0 {
            sm.highest_shader_model = 0x60;
            hr_sm = unsafe {
                device_check_feature_support(device, D3D12_FEATURE_SHADER_MODEL, &mut sm)
            };
        }
        if hr_sm < 0 {
            sm.highest_shader_model = 0x51;
            hr_sm = unsafe {
                device_check_feature_support(device, D3D12_FEATURE_SHADER_MODEL, &mut sm)
            };
        }
        if hr_sm < 0 {
            return (
                TestResult {
                    name: TEST_FEATURE_SUPPORT,
                    passed: false,
                    hresult: hr_sm as u32,
                    detail: format!(
                        "CheckFeatureSupport(SHADER_MODEL) failed: 0x{:08x}",
                        hr_sm as u32
                    ),
                },
                None,
            );
        }

        let report = FeatureSupportReport {
            highest_shader_model: sm.highest_shader_model,
            resource_binding_tier: opts.resource_binding_tier,
            resource_heap_tier: opts.resource_heap_tier,
            tiled_resources_tier: opts.tiled_resources_tier,
            uma: arch.uma != 0,
            tile_based_renderer: arch.tile_based_renderer != 0,
        };
        let detail = format!(
            "SM {} binding_tier={} heap_tier={} tiled_tier={} uma={}",
            shader_model_label(report.highest_shader_model),
            report.resource_binding_tier,
            report.resource_heap_tier,
            report.tiled_resources_tier,
            report.uma
        );
        (
            TestResult {
                name: TEST_FEATURE_SUPPORT,
                passed: true,
                hresult: 0,
                detail,
            },
            Some(report),
        )
    }

    fn run_hello_compute(
        device: *mut c_void,
        queue: *mut c_void,
        fence: *mut c_void,
        fence_value: &mut u64,
        serialize_rs: SerializeRootSigFn,
    ) -> TestResult {
        let param = D3d12RootParameterUav {
            parameter_type: D3D12_ROOT_PARAMETER_TYPE_UAV,
            _pad0: 0,
            shader_register: 0,
            register_space: 0,
            _pad_union: [0, 0],
            shader_visibility: D3D12_SHADER_VISIBILITY_ALL,
            _pad1: 0,
        };
        let rs_desc = D3d12RootSignatureDesc {
            num_parameters: 1,
            _pad0: 0,
            parameters: &param,
            num_static_samplers: 0,
            _pad1: 0,
            static_samplers: ptr::null(),
            flags: 0,
            _pad2: 0,
        };
        let mut blob = ComPtr::null();
        let mut err_blob = ComPtr::null();
        let hr = unsafe {
            serialize_rs(
                &rs_desc,
                D3D_ROOT_SIGNATURE_VERSION_1,
                blob.as_mut_ptr(),
                err_blob.as_mut_ptr(),
            )
        };
        if hr < 0 || blob.is_null() {
            return TestResult {
                name: TEST_HELLO_COMPUTE,
                passed: false,
                hresult: hr as u32,
                detail: format!("D3D12SerializeRootSignature failed: 0x{:08x}", hr as u32),
            };
        }
        let (rs_ptr, rs_len) = unsafe { blob_bytes(blob.as_ptr()) };
        let root_sig = match unsafe { device_create_root_signature(device, rs_ptr, rs_len) } {
            Ok(rs) => rs,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_COMPUTE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateRootSignature failed: 0x{:08x}", e as u32),
                };
            }
        };

        let cs_dxbc = build_hello_compute_dxbc();
        let pso_desc = D3d12ComputePipelineStateDesc {
            root_signature: root_sig.as_ptr(),
            cs: D3d12ShaderBytecode {
                bytecode: cs_dxbc.as_ptr().cast(),
                bytecode_length: cs_dxbc.len(),
            },
            node_mask: 0,
            cached_pso: D3d12CachedPipelineState {
                cached_blob: ptr::null(),
                cached_blob_size_in_bytes: 0,
            },
            flags: 0,
        };
        let pso = match unsafe { device_create_compute_pso(device, &pso_desc) } {
            Ok(p) => p,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_COMPUTE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateComputePipelineState failed: 0x{:08x}", e as u32),
                };
            }
        };

        let byte_size = (COMPUTE_ELEMENT_COUNT * 4) as u64;
        let uav_desc = buffer_desc(byte_size, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        let uav_buf = match unsafe {
            device_create_committed_resource(
                device,
                D3D12_HEAP_TYPE_DEFAULT,
                &uav_desc,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            )
        } {
            Ok(r) => r,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_COMPUTE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateCommittedResource(UAV) failed: 0x{:08x}", e as u32),
                };
            }
        };

        let rb_desc = buffer_desc(byte_size, D3D12_RESOURCE_FLAG_NONE);
        let rb_buf = match unsafe {
            device_create_committed_resource(
                device,
                D3D12_HEAP_TYPE_READBACK,
                &rb_desc,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )
        } {
            Ok(r) => r,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_COMPUTE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateCommittedResource(READBACK) failed: 0x{:08x}", e as u32),
                };
            }
        };

        let alloc = match unsafe {
            device_create_command_allocator(device, D3D12_COMMAND_LIST_TYPE_DIRECT)
        } {
            Ok(a) => a,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_COMPUTE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateCommandAllocator failed: 0x{:08x}", e as u32),
                };
            }
        };
        let list = match unsafe {
            device_create_command_list(
                device,
                D3D12_COMMAND_LIST_TYPE_DIRECT,
                alloc.as_ptr(),
                pso.as_ptr(),
            )
        } {
            Ok(l) => l,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_COMPUTE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateCommandList failed: 0x{:08x}", e as u32),
                };
            }
        };

        unsafe {
            cmd_set_compute_root_sig(list.as_ptr(), root_sig.as_ptr());
            cmd_set_compute_root_uav(list.as_ptr(), 0, resource_gpu_va(uav_buf.as_ptr()));
            cmd_dispatch(list.as_ptr(), COMPUTE_DISPATCH_GROUPS_X, 1, 1);
            cmd_transition(
                list.as_ptr(),
                uav_buf.as_ptr(),
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            );
            cmd_copy_buffer_region(list.as_ptr(), rb_buf.as_ptr(), 0, uav_buf.as_ptr(), 0, byte_size);
        }
        let hr = unsafe { cmd_close(list.as_ptr()) };
        if hr < 0 {
            return TestResult {
                name: TEST_HELLO_COMPUTE,
                passed: false,
                hresult: hr as u32,
                detail: format!("CommandList::Close failed: 0x{:08x}", hr as u32),
            };
        }

        unsafe { queue_execute(queue, &[list.as_ptr()]) };
        *fence_value += 1;
        if let Err(e) = unsafe { queue_signal_and_wait(queue, fence, *fence_value) } {
            return TestResult {
                name: TEST_HELLO_COMPUTE,
                passed: false,
                hresult: e as u32,
                detail: format!("Fence wait failed: 0x{:08x}", e as u32),
            };
        }

        let range = D3d12Range {
            begin: 0,
            end: byte_size as usize,
        };
        let mapped = match unsafe { resource_map(rb_buf.as_ptr(), Some(&range)) } {
            Ok(p) => p,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_COMPUTE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("Readback Map failed: 0x{:08x}", e as u32),
                };
            }
        };
        let mut words = [0u32; COMPUTE_ELEMENT_COUNT];
        unsafe {
            let bytes = core::slice::from_raw_parts(mapped, COMPUTE_ELEMENT_COUNT * 4);
            for (i, chunk) in bytes.chunks_exact(4).enumerate() {
                words[i] = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            }
            resource_unmap(rb_buf.as_ptr());
        }

        match verify_compute_output(&words) {
            Ok(()) => TestResult {
                name: TEST_HELLO_COMPUTE,
                passed: true,
                hresult: 0,
                detail: format!(
                    "verified {COMPUTE_ELEMENT_COUNT} u32 outputs [0x{:08x}..0x{:08x}]",
                    words[0],
                    words[COMPUTE_ELEMENT_COUNT - 1]
                ),
            },
            Err(msg) => TestResult {
                name: TEST_HELLO_COMPUTE,
                passed: false,
                hresult: 0x8000_4005,
                detail: msg,
            },
        }
    }

    fn run_hello_triangle(
        device: *mut c_void,
        queue: *mut c_void,
        fence: *mut c_void,
        fence_value: &mut u64,
        serialize_rs: SerializeRootSigFn,
    ) -> TestResult {
        let rs_desc = D3d12RootSignatureDesc {
            num_parameters: 0,
            _pad0: 0,
            parameters: ptr::null(),
            num_static_samplers: 0,
            _pad1: 0,
            static_samplers: ptr::null(),
            flags: 0,
            _pad2: 0,
        };
        let mut blob = ComPtr::null();
        let mut err_blob = ComPtr::null();
        let hr = unsafe {
            serialize_rs(
                &rs_desc,
                D3D_ROOT_SIGNATURE_VERSION_1,
                blob.as_mut_ptr(),
                err_blob.as_mut_ptr(),
            )
        };
        if hr < 0 || blob.is_null() {
            return TestResult {
                name: TEST_HELLO_TRIANGLE,
                passed: false,
                hresult: hr as u32,
                detail: format!("D3D12SerializeRootSignature failed: 0x{:08x}", hr as u32),
            };
        }
        let (rs_ptr, rs_len) = unsafe { blob_bytes(blob.as_ptr()) };
        let root_sig = match unsafe { device_create_root_signature(device, rs_ptr, rs_len) } {
            Ok(rs) => rs,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_TRIANGLE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateRootSignature failed: 0x{:08x}", e as u32),
                };
            }
        };

        let vs_dxbc = build_hello_triangle_vs_dxbc();
        let ps_dxbc = build_hello_triangle_ps_dxbc();
        let mut rt_blends = [D3d12RenderTargetBlendDesc::default(); 8];
        rt_blends[0] = D3d12RenderTargetBlendDesc {
            blend_enable: 0,
            logic_op_enable: 0,
            src_blend: 2,      // ONE
            dest_blend: 1,     // ZERO
            blend_op: 1,       // ADD
            src_blend_alpha: 2,
            dest_blend_alpha: 1,
            blend_op_alpha: 1,
            logic_op: 4,       // NOOP
            render_target_write_mask: D3D12_COLOR_WRITE_ENABLE_ALL,
            _pad: [0; 3],
        };
        let pso_desc = D3d12GraphicsPipelineStateDesc {
            root_signature: root_sig.as_ptr(),
            vs: D3d12ShaderBytecode {
                bytecode: vs_dxbc.as_ptr().cast(),
                bytecode_length: vs_dxbc.len(),
            },
            ps: D3d12ShaderBytecode {
                bytecode: ps_dxbc.as_ptr().cast(),
                bytecode_length: ps_dxbc.len(),
            },
            ds: D3d12ShaderBytecode {
                bytecode: ptr::null(),
                bytecode_length: 0,
            },
            hs: D3d12ShaderBytecode {
                bytecode: ptr::null(),
                bytecode_length: 0,
            },
            gs: D3d12ShaderBytecode {
                bytecode: ptr::null(),
                bytecode_length: 0,
            },
            stream_output: D3d12StreamOutputDesc {
                so_declaration: ptr::null(),
                num_entries: 0,
                buffer_strides: ptr::null(),
                num_strides: 0,
                rasterized_stream: 0,
            },
            blend_state: D3d12BlendDesc {
                alpha_to_coverage_enable: 0,
                independent_blend_enable: 0,
                render_target: rt_blends,
            },
            sample_mask: 0xFFFF_FFFF,
            rasterizer_state: D3d12RasterizerDesc {
                fill_mode: D3D12_FILL_MODE_SOLID,
                cull_mode: D3D12_CULL_MODE_NONE,
                front_counter_clockwise: 0,
                depth_bias: 0,
                depth_bias_clamp: 0.0,
                slope_scaled_depth_bias: 0.0,
                depth_clip_enable: 1,
                multisample_enable: 0,
                antialiased_line_enable: 0,
                forced_sample_count: 0,
                conservative_raster: 0,
            },
            depth_stencil_state: D3d12DepthStencilDesc::default(),
            input_layout: D3d12InputLayoutDesc {
                input_element_descs: ptr::null(),
                num_elements: 0,
            },
            ib_strip_cut_value: 0,
            primitive_topology_type: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            num_render_targets: 1,
            rtv_formats: [DXGI_FORMAT_R8G8B8A8_UNORM, 0, 0, 0, 0, 0, 0, 0],
            dsv_format: DXGI_FORMAT_UNKNOWN,
            sample_desc: DxgiSampleDesc {
                count: 1,
                quality: 0,
            },
            node_mask: 0,
            cached_pso: D3d12CachedPipelineState {
                cached_blob: ptr::null(),
                cached_blob_size_in_bytes: 0,
            },
            flags: 0,
        };
        let pso = match unsafe { device_create_graphics_pso(device, &pso_desc) } {
            Ok(p) => p,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_TRIANGLE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateGraphicsPipelineState failed: 0x{:08x}", e as u32),
                };
            }
        };

        let rt_desc = texture2d_rtv_desc(TRIANGLE_WIDTH, TRIANGLE_HEIGHT);
        let rt_tex = match unsafe {
            device_create_committed_resource(
                device,
                D3D12_HEAP_TYPE_DEFAULT,
                &rt_desc,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            )
        } {
            Ok(r) => r,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_TRIANGLE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateCommittedResource(RTV) failed: 0x{:08x}", e as u32),
                };
            }
        };

        let (footprint, total_bytes) =
            unsafe { device_get_copyable_footprints(device, &rt_desc) };
        let rb_desc = buffer_desc(total_bytes, D3D12_RESOURCE_FLAG_NONE);
        let rb_buf = match unsafe {
            device_create_committed_resource(
                device,
                D3D12_HEAP_TYPE_READBACK,
                &rb_desc,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )
        } {
            Ok(r) => r,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_TRIANGLE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateCommittedResource(READBACK) failed: 0x{:08x}", e as u32),
                };
            }
        };

        let rtv_heap = match unsafe {
            device_create_descriptor_heap(
                device,
                &D3d12DescriptorHeapDesc {
                    heap_type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                    num_descriptors: 1,
                    flags: D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
                    node_mask: 0,
                },
            )
        } {
            Ok(h) => h,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_TRIANGLE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateDescriptorHeap(RTV) failed: 0x{:08x}", e as u32),
                };
            }
        };
        let rtv_handle = unsafe { heap_cpu_start(rtv_heap.as_ptr()) };
        unsafe { device_create_rtv(device, rt_tex.as_ptr(), rtv_handle) };

        let alloc = match unsafe {
            device_create_command_allocator(device, D3D12_COMMAND_LIST_TYPE_DIRECT)
        } {
            Ok(a) => a,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_TRIANGLE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateCommandAllocator failed: 0x{:08x}", e as u32),
                };
            }
        };
        let list = match unsafe {
            device_create_command_list(
                device,
                D3D12_COMMAND_LIST_TYPE_DIRECT,
                alloc.as_ptr(),
                pso.as_ptr(),
            )
        } {
            Ok(l) => l,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_TRIANGLE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateCommandList failed: 0x{:08x}", e as u32),
                };
            }
        };

        let vp = D3d12Viewport {
            top_left_x: 0.0,
            top_left_y: 0.0,
            width: TRIANGLE_WIDTH as f32,
            height: TRIANGLE_HEIGHT as f32,
            min_depth: 0.0,
            max_depth: 1.0,
        };
        let scissor = D3d12Rect {
            left: 0,
            top: 0,
            right: TRIANGLE_WIDTH as i32,
            bottom: TRIANGLE_HEIGHT as i32,
        };
        let dst_loc = D3d12TextureCopyLocation {
            resource: rb_buf.as_ptr(),
            copy_type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            u: D3d12TextureCopyLocationUnion {
                placed_footprint: footprint,
            },
        };
        let src_loc = D3d12TextureCopyLocation {
            resource: rt_tex.as_ptr(),
            copy_type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            u: D3d12TextureCopyLocationUnion {
                subresource_index: 0,
            },
        };

        unsafe {
            cmd_set_graphics_root_sig(list.as_ptr(), root_sig.as_ptr());
            cmd_set_pso(list.as_ptr(), pso.as_ptr());
            cmd_rs_set_viewports(list.as_ptr(), &vp);
            cmd_rs_set_scissor_rects(list.as_ptr(), &scissor);
            cmd_om_set_render_targets(list.as_ptr(), &rtv_handle);
            cmd_clear_rtv(list.as_ptr(), rtv_handle, &TRIANGLE_CLEAR_RGBA);
            cmd_ia_set_primitive_topology(list.as_ptr(), D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            cmd_draw_instanced(list.as_ptr(), 3, 1, 0, 0);
            cmd_transition(
                list.as_ptr(),
                rt_tex.as_ptr(),
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            );
            cmd_copy_texture_region(list.as_ptr(), &dst_loc, &src_loc);
        }
        let hr = unsafe { cmd_close(list.as_ptr()) };
        if hr < 0 {
            return TestResult {
                name: TEST_HELLO_TRIANGLE,
                passed: false,
                hresult: hr as u32,
                detail: format!("CommandList::Close failed: 0x{:08x}", hr as u32),
            };
        }

        unsafe { queue_execute(queue, &[list.as_ptr()]) };
        *fence_value += 1;
        if let Err(e) = unsafe { queue_signal_and_wait(queue, fence, *fence_value) } {
            return TestResult {
                name: TEST_HELLO_TRIANGLE,
                passed: false,
                hresult: e as u32,
                detail: format!("Fence wait failed: 0x{:08x}", e as u32),
            };
        }

        let range = D3d12Range {
            begin: 0,
            end: total_bytes as usize,
        };
        let mapped = match unsafe { resource_map(rb_buf.as_ptr(), Some(&range)) } {
            Ok(p) => p,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_TRIANGLE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("Readback Map failed: 0x{:08x}", e as u32),
                };
            }
        };
        let pixels = unsafe { core::slice::from_raw_parts(mapped, total_bytes as usize) }.to_vec();
        unsafe { resource_unmap(rb_buf.as_ptr()) };

        match verify_triangle_readback(
            &pixels,
            TRIANGLE_WIDTH,
            TRIANGLE_HEIGHT,
            footprint.footprint.row_pitch as usize,
        ) {
            Ok(stats) => TestResult {
                name: TEST_HELLO_TRIANGLE,
                passed: true,
                hresult: 0,
                detail: format!(
                    "verified center={:?} corner={:?} triangle_px={} clear_px={}",
                    stats.center_rgba,
                    stats.corner_rgba,
                    stats.triangle_pixel_count,
                    stats.clear_pixel_count
                ),
            },
            Err(msg) => TestResult {
                name: TEST_HELLO_TRIANGLE,
                passed: false,
                hresult: 0x8000_4005,
                detail: msg,
            },
        }
    }

    fn run_hello_texture(
        device: *mut c_void,
        queue: *mut c_void,
        fence: *mut c_void,
        fence_value: &mut u64,
    ) -> TestResult {
        let tex_desc = texture2d_desc(TEXTURE_WIDTH, TEXTURE_HEIGHT, D3D12_RESOURCE_FLAG_NONE);
        let src_tex = match unsafe {
            device_create_committed_resource(
                device,
                D3D12_HEAP_TYPE_DEFAULT,
                &tex_desc,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )
        } {
            Ok(r) => r,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_TEXTURE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateCommittedResource(src Texture2D) failed: 0x{:08x}", e as u32),
                };
            }
        };
        let dst_tex = match unsafe {
            device_create_committed_resource(
                device,
                D3D12_HEAP_TYPE_DEFAULT,
                &tex_desc,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )
        } {
            Ok(r) => r,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_TEXTURE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateCommittedResource(dst Texture2D) failed: 0x{:08x}", e as u32),
                };
            }
        };

        let (footprint, total_bytes) =
            unsafe { device_get_copyable_footprints(device, &tex_desc) };
        let buf_desc = buffer_desc(total_bytes, D3D12_RESOURCE_FLAG_NONE);
        let upload_buf = match unsafe {
            device_create_committed_resource(
                device,
                D3D12_HEAP_TYPE_UPLOAD,
                &buf_desc,
                D3D12_RESOURCE_STATE_GENERIC_READ,
            )
        } {
            Ok(r) => r,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_TEXTURE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateCommittedResource(UPLOAD) failed: 0x{:08x}", e as u32),
                };
            }
        };
        let readback_buf = match unsafe {
            device_create_committed_resource(
                device,
                D3D12_HEAP_TYPE_READBACK,
                &buf_desc,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )
        } {
            Ok(r) => r,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_TEXTURE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateCommittedResource(READBACK) failed: 0x{:08x}", e as u32),
                };
            }
        };

        let row_pitch = footprint.footprint.row_pitch as usize;
        let empty_range = D3d12Range { begin: 0, end: 0 };
        let mapped_up = match unsafe { resource_map(upload_buf.as_ptr(), Some(&empty_range)) } {
            Ok(p) => p,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_TEXTURE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("Upload Map failed: 0x{:08x}", e as u32),
                };
            }
        };
        unsafe {
            let slice = core::slice::from_raw_parts_mut(mapped_up, total_bytes as usize);
            fill_hello_texture_upload(slice, TEXTURE_WIDTH, TEXTURE_HEIGHT, row_pitch);
            resource_unmap(upload_buf.as_ptr());
        }

        let alloc = match unsafe {
            device_create_command_allocator(device, D3D12_COMMAND_LIST_TYPE_DIRECT)
        } {
            Ok(a) => a,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_TEXTURE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateCommandAllocator failed: 0x{:08x}", e as u32),
                };
            }
        };
        let list = match unsafe {
            device_create_command_list(
                device,
                D3D12_COMMAND_LIST_TYPE_DIRECT,
                alloc.as_ptr(),
                ptr::null_mut(),
            )
        } {
            Ok(l) => l,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_TEXTURE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateCommandList failed: 0x{:08x}", e as u32),
                };
            }
        };

        let upload_loc = D3d12TextureCopyLocation {
            resource: upload_buf.as_ptr(),
            copy_type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            u: D3d12TextureCopyLocationUnion {
                placed_footprint: footprint,
            },
        };
        let src_loc = D3d12TextureCopyLocation {
            resource: src_tex.as_ptr(),
            copy_type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            u: D3d12TextureCopyLocationUnion {
                subresource_index: 0,
            },
        };
        let dst_loc = D3d12TextureCopyLocation {
            resource: dst_tex.as_ptr(),
            copy_type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            u: D3d12TextureCopyLocationUnion {
                subresource_index: 0,
            },
        };
        let rb_loc = D3d12TextureCopyLocation {
            resource: readback_buf.as_ptr(),
            copy_type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            u: D3d12TextureCopyLocationUnion {
                placed_footprint: footprint,
            },
        };

        unsafe {
            cmd_copy_texture_region(list.as_ptr(), &src_loc, &upload_loc);
            cmd_transition(
                list.as_ptr(),
                src_tex.as_ptr(),
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            );
            cmd_copy_texture_region(list.as_ptr(), &dst_loc, &src_loc);
            cmd_transition(
                list.as_ptr(),
                dst_tex.as_ptr(),
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            );
            cmd_copy_texture_region(list.as_ptr(), &rb_loc, &dst_loc);
        }
        let hr_close = unsafe { cmd_close(list.as_ptr()) };
        if hr_close < 0 {
            return TestResult {
                name: TEST_HELLO_TEXTURE,
                passed: false,
                hresult: hr_close as u32,
                detail: format!("CommandList::Close failed: 0x{:08x}", hr_close as u32),
            };
        }

        unsafe { queue_execute(queue, &[list.as_ptr()]) };
        *fence_value += 1;
        if let Err(e) = unsafe { queue_signal_and_wait(queue, fence, *fence_value) } {
            return TestResult {
                name: TEST_HELLO_TEXTURE,
                passed: false,
                hresult: e as u32,
                detail: format!("Fence wait failed: 0x{:08x}", e as u32),
            };
        }

        let read_range = D3d12Range {
            begin: 0,
            end: total_bytes as usize,
        };
        let mapped_rb = match unsafe { resource_map(readback_buf.as_ptr(), Some(&read_range)) } {
            Ok(p) => p,
            Err(e) => {
                return TestResult {
                    name: TEST_HELLO_TEXTURE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("Readback Map failed: 0x{:08x}", e as u32),
                };
            }
        };
        let verify = unsafe {
            let slice = core::slice::from_raw_parts(mapped_rb, total_bytes as usize);
            verify_hello_texture_readback(slice, TEXTURE_WIDTH, TEXTURE_HEIGHT, row_pitch)
        };
        unsafe { resource_unmap(readback_buf.as_ptr()) };

        match verify {
            Ok(texels) => TestResult {
                name: TEST_HELLO_TEXTURE,
                passed: true,
                hresult: 0,
                detail: format!(
                    "UPLOAD->DEFAULT->DEFAULT->READBACK {TEXTURE_WIDTH}x{TEXTURE_HEIGHT} RGBA8 copy verified ({texels} texels)"
                ),
            },
            Err(msg) => TestResult {
                name: TEST_HELLO_TEXTURE,
                passed: false,
                hresult: 0x8000_4005,
                detail: format!("HelloTexture verification failed: {msg}"),
            },
        }
    }

    fn run_multi_list_execute(
        device: *mut c_void,
        queue: *mut c_void,
        fence: *mut c_void,
        fence_value: &mut u64,
    ) -> TestResult {
        // List 1: Clear RTV texture to clear color and transition to COPY_SOURCE.
        // List 2: Copy texture to readback buffer. Submitted together via ExecuteCommandLists(2, ...).
        let rt_desc = texture2d_rtv_desc(16, 16);
        let rt_tex = match unsafe {
            device_create_committed_resource(
                device,
                D3D12_HEAP_TYPE_DEFAULT,
                &rt_desc,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            )
        } {
            Ok(r) => r,
            Err(e) => {
                return TestResult {
                    name: TEST_MULTI_LIST_EXECUTE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateCommittedResource(RTV) failed: 0x{:08x}", e as u32),
                };
            }
        };
        let (footprint, total_bytes) =
            unsafe { device_get_copyable_footprints(device, &rt_desc) };
        let rb_desc = buffer_desc(total_bytes, D3D12_RESOURCE_FLAG_NONE);
        let rb_buf = match unsafe {
            device_create_committed_resource(
                device,
                D3D12_HEAP_TYPE_READBACK,
                &rb_desc,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )
        } {
            Ok(r) => r,
            Err(e) => {
                return TestResult {
                    name: TEST_MULTI_LIST_EXECUTE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateCommittedResource(READBACK) failed: 0x{:08x}", e as u32),
                };
            }
        };
        let rtv_heap = match unsafe {
            device_create_descriptor_heap(
                device,
                &D3d12DescriptorHeapDesc {
                    heap_type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                    num_descriptors: 1,
                    flags: D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
                    node_mask: 0,
                },
            )
        } {
            Ok(h) => h,
            Err(e) => {
                return TestResult {
                    name: TEST_MULTI_LIST_EXECUTE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateDescriptorHeap failed: 0x{:08x}", e as u32),
                };
            }
        };
        let rtv_handle = unsafe { heap_cpu_start(rtv_heap.as_ptr()) };
        unsafe { device_create_rtv(device, rt_tex.as_ptr(), rtv_handle) };

        let alloc1 = match unsafe {
            device_create_command_allocator(device, D3D12_COMMAND_LIST_TYPE_DIRECT)
        } {
            Ok(a) => a,
            Err(e) => {
                return TestResult {
                    name: TEST_MULTI_LIST_EXECUTE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateCommandAllocator(1) failed: 0x{:08x}", e as u32),
                };
            }
        };
        let alloc2 = match unsafe {
            device_create_command_allocator(device, D3D12_COMMAND_LIST_TYPE_DIRECT)
        } {
            Ok(a) => a,
            Err(e) => {
                return TestResult {
                    name: TEST_MULTI_LIST_EXECUTE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateCommandAllocator(2) failed: 0x{:08x}", e as u32),
                };
            }
        };
        let list1 = match unsafe {
            device_create_command_list(
                device,
                D3D12_COMMAND_LIST_TYPE_DIRECT,
                alloc1.as_ptr(),
                ptr::null_mut(),
            )
        } {
            Ok(l) => l,
            Err(e) => {
                return TestResult {
                    name: TEST_MULTI_LIST_EXECUTE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateCommandList(1) failed: 0x{:08x}", e as u32),
                };
            }
        };
        let list2 = match unsafe {
            device_create_command_list(
                device,
                D3D12_COMMAND_LIST_TYPE_DIRECT,
                alloc2.as_ptr(),
                ptr::null_mut(),
            )
        } {
            Ok(l) => l,
            Err(e) => {
                return TestResult {
                    name: TEST_MULTI_LIST_EXECUTE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("CreateCommandList(2) failed: 0x{:08x}", e as u32),
                };
            }
        };

        let dst_loc = D3d12TextureCopyLocation {
            resource: rb_buf.as_ptr(),
            copy_type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            u: D3d12TextureCopyLocationUnion {
                placed_footprint: footprint,
            },
        };
        let src_loc = D3d12TextureCopyLocation {
            resource: rt_tex.as_ptr(),
            copy_type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            u: D3d12TextureCopyLocationUnion {
                subresource_index: 0,
            },
        };

        unsafe {
            cmd_clear_rtv(list1.as_ptr(), rtv_handle, &TRIANGLE_FILL_RGBA);
            cmd_transition(
                list1.as_ptr(),
                rt_tex.as_ptr(),
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            );
            cmd_copy_texture_region(list2.as_ptr(), &dst_loc, &src_loc);
        }
        let hr1 = unsafe { cmd_close(list1.as_ptr()) };
        let hr2 = unsafe { cmd_close(list2.as_ptr()) };
        if hr1 < 0 || hr2 < 0 {
            let hr = if hr1 < 0 { hr1 } else { hr2 };
            return TestResult {
                name: TEST_MULTI_LIST_EXECUTE,
                passed: false,
                hresult: hr as u32,
                detail: format!("CommandList::Close failed: 0x{:08x}", hr as u32),
            };
        }

        unsafe { queue_execute(queue, &[list1.as_ptr(), list2.as_ptr()]) };
        *fence_value += 1;
        if let Err(e) = unsafe { queue_signal_and_wait(queue, fence, *fence_value) } {
            return TestResult {
                name: TEST_MULTI_LIST_EXECUTE,
                passed: false,
                hresult: e as u32,
                detail: format!("Fence wait failed: 0x{:08x}", e as u32),
            };
        }

        let range = D3d12Range {
            begin: 0,
            end: 4,
        };
        let mapped = match unsafe { resource_map(rb_buf.as_ptr(), Some(&range)) } {
            Ok(p) => p,
            Err(e) => {
                return TestResult {
                    name: TEST_MULTI_LIST_EXECUTE,
                    passed: false,
                    hresult: e as u32,
                    detail: format!("Readback Map failed: 0x{:08x}", e as u32),
                };
            }
        };
        let px = unsafe { [*(mapped), *(mapped.add(1)), *(mapped.add(2)), *(mapped.add(3))] };
        unsafe { resource_unmap(rb_buf.as_ptr()) };

        if rgba_within_tolerance(px, TRIANGLE_FILL_U8, 2) {
            TestResult {
                name: TEST_MULTI_LIST_EXECUTE,
                passed: true,
                hresult: 0,
                detail: format!("ExecuteCommandLists(2) ordered clear+copy verified px={px:?}"),
            }
        } else {
            TestResult {
                name: TEST_MULTI_LIST_EXECUTE,
                passed: false,
                hresult: 0x8000_4005,
                detail: format!(
                    "ExecuteCommandLists(2) readback mismatch: expected {:?}, got {:?}",
                    TRIANGLE_FILL_U8, px
                ),
            }
        }
    }

    unsafe extern "system" fn qual_wnd_proc(
        hwnd: *mut c_void,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        let user32 = load_sys32("user32.dll");
        if !user32.is_null() {
            let def_p = unsafe { GetProcAddress(user32, b"DefWindowProcW\0".as_ptr()) };
            if !def_p.is_null() {
                type DefFn =
                    unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize;
                let def: DefFn = unsafe { core::mem::transmute(def_p) };
                let ret = unsafe { def(hwnd, msg, wparam, lparam) };
                unsafe { FreeLibrary(user32) };
                return ret;
            }
            unsafe { FreeLibrary(user32) };
        }
        0
    }

    fn run_dxgi_flip_swapchain(
        factory: *mut c_void,
        queue: *mut c_void,
        fence: *mut c_void,
        fence_value: &mut u64,
        visible: bool,
    ) -> TestResult {
        let user32 = load_sys32("user32.dll");
        if user32.is_null() {
            return TestResult {
                name: TEST_DXGI_FLIP_SWAPCHAIN,
                passed: false,
                hresult: 0x8000_4005,
                detail: "failed to load user32.dll".into(),
            };
        }
        let reg_p = unsafe { GetProcAddress(user32, b"RegisterClassExW\0".as_ptr()) };
        let create_p = unsafe { GetProcAddress(user32, b"CreateWindowExW\0".as_ptr()) };
        let destroy_p = unsafe { GetProcAddress(user32, b"DestroyWindow\0".as_ptr()) };
        if reg_p.is_null() || create_p.is_null() || destroy_p.is_null() {
            unsafe { FreeLibrary(user32) };
            return TestResult {
                name: TEST_DXGI_FLIP_SWAPCHAIN,
                passed: false,
                hresult: 0x8000_4005,
                detail: "missing user32.dll window procedures".into(),
            };
        }
        type RegisterFn = unsafe extern "system" fn(*const WndClassExW) -> u16;
        type CreateWinFn = unsafe extern "system" fn(
            u32,
            *const u16,
            *const u16,
            u32,
            i32,
            i32,
            i32,
            i32,
            *mut c_void,
            *mut c_void,
            *mut c_void,
            *mut c_void,
        ) -> *mut c_void;
        type DestroyWinFn = unsafe extern "system" fn(*mut c_void) -> i32;
        let register_class: RegisterFn = unsafe { core::mem::transmute(reg_p) };
        let create_window: CreateWinFn = unsafe { core::mem::transmute(create_p) };
        let destroy_window: DestroyWinFn = unsafe { core::mem::transmute(destroy_p) };

        let class_name: Vec<u16> = "QemuLightningD3D12QualWnd\0".encode_utf16().collect();
        let title: Vec<u16> = "QemuLightningD3D12Qual\0".encode_utf16().collect();
        let hinst = unsafe { GetModuleHandleW(ptr::null()) };
        let wc = WndClassExW {
            cb_size: size_of::<WndClassExW>() as u32,
            style: 0,
            lpfn_wnd_proc: qual_wnd_proc,
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinst,
            h_icon: ptr::null_mut(),
            h_cursor: ptr::null_mut(),
            hbr_background: ptr::null_mut(),
            lpsz_menu_name: ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
            h_icon_sm: ptr::null_mut(),
        };
        unsafe { register_class(&wc) };

        let style = if visible {
            WS_OVERLAPPEDWINDOW | WS_VISIBLE
        } else {
            WS_OVERLAPPEDWINDOW
        };
        let hwnd = unsafe {
            create_window(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                style,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                256,
                256,
                ptr::null_mut(),
                ptr::null_mut(),
                hinst,
                ptr::null_mut(),
            )
        };
        if hwnd.is_null() {
            unsafe { FreeLibrary(user32) };
            return TestResult {
                name: TEST_DXGI_FLIP_SWAPCHAIN,
                passed: false,
                hresult: 0x8000_4005,
                detail: "CreateWindowExW returned null HWND".into(),
            };
        }

        let sc_desc = DxgiSwapChainDesc1 {
            width: 256,
            height: 256,
            format: DXGI_FORMAT_R8G8B8A8_UNORM,
            stereo: 0,
            sample_desc: DxgiSampleDesc {
                count: 1,
                quality: 0,
            },
            buffer_usage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            buffer_count: 2,
            scaling: DXGI_SCALING_STRETCH,
            swap_effect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            alpha_mode: DXGI_ALPHA_MODE_UNSPECIFIED,
            flags: 0,
        };
        // IDXGIFactory2::CreateSwapChainForHwnd is vtable slot 15.
        type CreateScFn = unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *mut c_void,
            *const DxgiSwapChainDesc1,
            *const c_void,
            *mut c_void,
            *mut *mut c_void,
        ) -> i32;
        let create_sc: CreateScFn = unsafe { core::mem::transmute(*vtbl(factory).add(15)) };
        let mut swapchain = ComPtr::null();
        let hr = unsafe {
            create_sc(
                factory,
                queue,
                hwnd,
                &sc_desc,
                ptr::null(),
                ptr::null_mut(),
                swapchain.as_mut_ptr(),
            )
        };
        if hr < 0 || swapchain.is_null() {
            unsafe {
                destroy_window(hwnd);
                FreeLibrary(user32);
            }
            return TestResult {
                name: TEST_DXGI_FLIP_SWAPCHAIN,
                passed: false,
                hresult: hr as u32,
                detail: format!("CreateSwapChainForHwnd(FLIP_DISCARD) failed: 0x{:08x}", hr as u32),
            };
        }

        // IDXGISwapChain::Present is vtable slot 8.
        type PresentFn = unsafe extern "system" fn(*mut c_void, u32, u32) -> i32;
        let present: PresentFn = unsafe { core::mem::transmute(*vtbl(swapchain.as_ptr()).add(8)) };
        let phr = unsafe { present(swapchain.as_ptr(), 1, 0) };
        let wait_res = if phr >= 0 {
            *fence_value += 1;
            unsafe { queue_signal_and_wait(queue, fence, *fence_value) }
        } else {
            Err(phr)
        };

        drop(swapchain);
        unsafe {
            destroy_window(hwnd);
            FreeLibrary(user32);
        }

        if phr < 0 {
            TestResult {
                name: TEST_DXGI_FLIP_SWAPCHAIN,
                passed: false,
                hresult: phr as u32,
                detail: format!("IDXGISwapChain::Present(1, 0) failed: 0x{:08x}", phr as u32),
            }
        } else if let Err(e) = wait_res {
            TestResult {
                name: TEST_DXGI_FLIP_SWAPCHAIN,
                passed: false,
                hresult: e as u32,
                detail: format!("Post-Present fence wait failed: 0x{:08x}", e as u32),
            }
        } else {
            TestResult {
                name: TEST_DXGI_FLIP_SWAPCHAIN,
                passed: true,
                hresult: 0,
                detail: "FLIP_DISCARD 2-buffer swapchain Present(1, 0) + fence wait succeeded".into(),
            }
        }
    }

    pub fn run(opts: &CliOptions) -> QualificationReport {
        let mut report = QualificationReport {
            debug_layer_requested: opts.debug_layer,
            debug_layer_enabled: false,
            adapter: None,
            feature_support: None,
            tests: Vec::new(),
        };

        let dxgi = load_sys32("dxgi.dll");
        let d3d12 = load_sys32("d3d12.dll");
        if dxgi.is_null() || d3d12.is_null() {
            report.tests.push(TestResult {
                name: TEST_ADAPTER_AND_DEVICE,
                passed: false,
                hresult: 0x8007_007E,
                detail: "missing system dxgi.dll or d3d12.dll".into(),
            });
            return report;
        }

        if opts.debug_layer {
            let dbg_p = unsafe { GetProcAddress(d3d12, b"D3D12GetDebugInterface\0".as_ptr()) };
            if !dbg_p.is_null() {
                type GetDebugFn =
                    unsafe extern "system" fn(*const Guid, *mut *mut c_void) -> i32;
                let get_debug: GetDebugFn = unsafe { core::mem::transmute(dbg_p) };
                let mut dbg = ComPtr::null();
                if unsafe { get_debug(&IID_ID3D12_DEBUG, dbg.as_mut_ptr()) } >= 0 && !dbg.is_null()
                {
                    type EnableFn = unsafe extern "system" fn(*mut c_void);
                    let enable: EnableFn =
                        unsafe { core::mem::transmute(*vtbl(dbg.as_ptr()).add(3)) };
                    unsafe { enable(dbg.as_ptr()) };
                    report.debug_layer_enabled = true;
                    println!("DEBUG_LAYER enabled");
                } else {
                    println!("DEBUG_LAYER requested but unavailable on this system");
                }
            }
        }

        let factory_p = unsafe { GetProcAddress(dxgi, b"CreateDXGIFactory1\0".as_ptr()) };
        let device_p = unsafe { GetProcAddress(d3d12, b"D3D12CreateDevice\0".as_ptr()) };
        let serialize_p =
            unsafe { GetProcAddress(d3d12, b"D3D12SerializeRootSignature\0".as_ptr()) };
        if factory_p.is_null() || device_p.is_null() || serialize_p.is_null() {
            report.tests.push(TestResult {
                name: TEST_ADAPTER_AND_DEVICE,
                passed: false,
                hresult: 0x8007_007F,
                detail: "missing DXGI/D3D12 entry points".into(),
            });
            unsafe {
                FreeLibrary(d3d12);
                FreeLibrary(dxgi);
            }
            return report;
        }

        type CreateFactoryFn = unsafe extern "system" fn(*const Guid, *mut *mut c_void) -> i32;
        type CreateDeviceFn =
            unsafe extern "system" fn(*mut c_void, u32, *const Guid, *mut *mut c_void) -> i32;
        let create_factory: CreateFactoryFn = unsafe { core::mem::transmute(factory_p) };
        let create_device: CreateDeviceFn = unsafe { core::mem::transmute(device_p) };
        let serialize_rs: SerializeRootSigFn = unsafe { core::mem::transmute(serialize_p) };

        let mut factory = ComPtr::null();
        let fhr = unsafe { create_factory(&IID_IDXGI_FACTORY4, factory.as_mut_ptr()) };
        if fhr < 0 || factory.is_null() {
            report.tests.push(TestResult {
                name: TEST_ADAPTER_AND_DEVICE,
                passed: false,
                hresult: fhr as u32,
                detail: format!("CreateDXGIFactory1(IDXGIFactory4) failed: 0x{:08x}", fhr as u32),
            });
            unsafe {
                FreeLibrary(d3d12);
                FreeLibrary(dxgi);
            }
            return report;
        }

        type EnumAdapters1Fn =
            unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
        let enum_adapters1: EnumAdapters1Fn =
            unsafe { core::mem::transmute(*vtbl(factory.as_ptr()).add(12)) };

        let mut chosen_adapter = ComPtr::null();
        for index in 0u32.. {
            let mut adapter = ComPtr::null();
            let st = unsafe { enum_adapters1(factory.as_ptr(), index, adapter.as_mut_ptr()) };
            if st == DXGI_ERROR_NOT_FOUND || st < 0 {
                break;
            }
            type GetDesc1Fn =
                unsafe extern "system" fn(*mut c_void, *mut DxgiAdapterDesc1) -> i32;
            let get_desc1: GetDesc1Fn =
                unsafe { core::mem::transmute(*vtbl(adapter.as_ptr()).add(10)) };
            let mut desc: DxgiAdapterDesc1 = unsafe { core::mem::zeroed() };
            if unsafe { get_desc1(adapter.as_ptr(), &mut desc) } >= 0 {
                let name = utf16_nul_to_string(&desc.description);
                if is_lightning_hardware_adapter(desc.vendor_id, desc.device_id, desc.flags, &name)
                {
                    let umd = query_umd_filename(desc.adapter_luid);
                    println!(
                        "ADAPTER index={index} vendor=0x{:04x} device=0x{:04x} luid={:08x}:{:08x} umd={umd} name={name}",
                        desc.vendor_id,
                        desc.device_id,
                        desc.adapter_luid.high_part as u32,
                        desc.adapter_luid.low_part
                    );
                    report.adapter = Some(AdapterReport {
                        name,
                        vendor_id: desc.vendor_id,
                        device_id: desc.device_id,
                        luid_high: desc.adapter_luid.high_part as u32,
                        luid_low: desc.adapter_luid.low_part,
                        dedicated_video_memory_mb: (desc.dedicated_video_memory as u64)
                            / (1024 * 1024),
                        umd_file_name: umd,
                    });
                    chosen_adapter = adapter;
                    break;
                }
            }
        }

        if chosen_adapter.is_null() {
            report.tests.push(TestResult {
                name: TEST_ADAPTER_AND_DEVICE,
                passed: false,
                hresult: DXGI_ERROR_NOT_FOUND as u32,
                detail: "no Lightning hardware adapter found (WARP rejected)".into(),
            });
            drop(factory);
            unsafe {
                FreeLibrary(d3d12);
                FreeLibrary(dxgi);
            }
            return report;
        }

        let mut device = ComPtr::null();
        let dhr = unsafe {
            create_device(
                chosen_adapter.as_ptr(),
                D3D_FEATURE_LEVEL_11_0,
                &IID_ID3D12_DEVICE,
                device.as_mut_ptr(),
            )
        };
        if dhr < 0 || device.is_null() {
            report.tests.push(TestResult {
                name: TEST_ADAPTER_AND_DEVICE,
                passed: false,
                hresult: dhr as u32,
                detail: format!("D3D12CreateDevice(FL 11_0) failed: 0x{:08x}", dhr as u32),
            });
            drop(chosen_adapter);
            drop(factory);
            unsafe {
                FreeLibrary(d3d12);
                FreeLibrary(dxgi);
            }
            return report;
        }
        report.tests.push(TestResult {
            name: TEST_ADAPTER_AND_DEVICE,
            passed: true,
            hresult: 0,
            detail: "D3D12CreateDevice(FL 11_0) succeeded on Lightning hardware adapter".into(),
        });

        let (feat_res, feat_info) = run_feature_support(device.as_ptr());
        report.feature_support = feat_info;
        report.tests.push(feat_res);

        let queue_desc = D3d12CommandQueueDesc {
            queue_type: D3D12_COMMAND_LIST_TYPE_DIRECT,
            priority: 0,
            flags: D3D12_COMMAND_QUEUE_FLAG_NONE,
            node_mask: 0,
        };
        let queue = match unsafe { device_create_command_queue(device.as_ptr(), &queue_desc) } {
            Ok(q) => q,
            Err(e) => {
                for name in [
                    TEST_HELLO_COMPUTE,
                    TEST_HELLO_TRIANGLE,
                    TEST_HELLO_TEXTURE,
                    TEST_MULTI_LIST_EXECUTE,
                    TEST_DXGI_FLIP_SWAPCHAIN,
                ] {
                    report.tests.push(TestResult {
                        name,
                        passed: false,
                        hresult: e as u32,
                        detail: format!("CreateCommandQueue failed: 0x{:08x}", e as u32),
                    });
                }
                drop(device);
                drop(chosen_adapter);
                drop(factory);
                unsafe {
                    FreeLibrary(d3d12);
                    FreeLibrary(dxgi);
                }
                return report;
            }
        };
        let fence = match unsafe { device_create_fence(device.as_ptr(), 0) } {
            Ok(f) => f,
            Err(e) => {
                for name in [
                    TEST_HELLO_COMPUTE,
                    TEST_HELLO_TRIANGLE,
                    TEST_HELLO_TEXTURE,
                    TEST_MULTI_LIST_EXECUTE,
                    TEST_DXGI_FLIP_SWAPCHAIN,
                ] {
                    report.tests.push(TestResult {
                        name,
                        passed: false,
                        hresult: e as u32,
                        detail: format!("CreateFence failed: 0x{:08x}", e as u32),
                    });
                }
                drop(queue);
                drop(device);
                drop(chosen_adapter);
                drop(factory);
                unsafe {
                    FreeLibrary(d3d12);
                    FreeLibrary(dxgi);
                }
                return report;
            }
        };

        let mut fence_value = 0u64;
        report.tests.push(run_hello_compute(
            device.as_ptr(),
            queue.as_ptr(),
            fence.as_ptr(),
            &mut fence_value,
            serialize_rs,
        ));
        report.tests.push(run_hello_triangle(
            device.as_ptr(),
            queue.as_ptr(),
            fence.as_ptr(),
            &mut fence_value,
            serialize_rs,
        ));
        report.tests.push(run_hello_texture(
            device.as_ptr(),
            queue.as_ptr(),
            fence.as_ptr(),
            &mut fence_value,
        ));
        report.tests.push(run_multi_list_execute(
            device.as_ptr(),
            queue.as_ptr(),
            fence.as_ptr(),
            &mut fence_value,
        ));
        report.tests.push(run_dxgi_flip_swapchain(
            factory.as_ptr(),
            queue.as_ptr(),
            fence.as_ptr(),
            &mut fence_value,
            opts.visible_window,
        ));

        drop(fence);
        drop(queue);
        drop(device);
        drop(chosen_adapter);
        drop(factory);
        unsafe {
            FreeLibrary(d3d12);
            FreeLibrary(dxgi);
        }
        report
    }
}

fn print_usage() {
    println!("Usage: QemuLightningD3D12Qual [--debug-layer] [--visible-window] [--json <path>]");
}

fn main() -> ExitCode {
    let opts = match parse_cli_args(std::env::args()) {
        Ok(o) => o,
        Err(err) => {
            eprintln!("error: {err}");
            print_usage();
            return ExitCode::from(2);
        }
    };
    if opts.show_help {
        print_usage();
        return ExitCode::SUCCESS;
    }

    #[cfg(windows)]
    {
        let report = win::run(&opts);
        for t in &report.tests {
            println!(
                "[{}] {} hr=0x{:08x} {}",
                if t.passed { "PASS" } else { "FAIL" },
                t.name,
                t.hresult,
                t.detail
            );
        }
        println!(
            "QUALIFICATION SUMMARY passed={}/{} testing_credit={}",
            report.passed_count(),
            report.tests.len(),
            report.testing_credit()
        );
        if let Some(path) = &opts.json_path {
            if let Err(err) = fs::write(path, report.to_json()) {
                eprintln!("failed to write JSON report to {}: {err}", path.display());
                return ExitCode::from(3);
            }
            println!("JSON report written to {}", path.display());
        }
        if report.all_passed() {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(1)
        }
    }

    #[cfg(not(windows))]
    {
        let report = QualificationReport {
            debug_layer_requested: opts.debug_layer,
            debug_layer_enabled: false,
            adapter: None,
            feature_support: None,
            tests: vec![TestResult {
                name: TEST_ADAPTER_AND_DEVICE,
                passed: false,
                hresult: 0x8000_4001,
                detail: "QemuLightningD3D12Qual requires Windows DXGI/D3D12 runtime".into(),
            }],
        };
        println!("QemuLightningD3D12Qual requires Windows DXGI/D3D12 runtime");
        if let Some(path) = &opts.json_path {
            let _ = fs::write(path, report.to_json());
        }
        ExitCode::from(4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_compute_vs_ps_dxbc_containers_have_valid_headers_chunks_and_checksums() {
        let cs = build_hello_compute_dxbc();
        let cs_chunks = verify_dxbc_container(&cs).expect("compute DXBC must verify");
        assert!(cs_chunks.iter().any(|(tag, _)| tag == b"ISGN"));
        assert!(cs_chunks.iter().any(|(tag, _)| tag == b"OSGN"));
        assert!(cs_chunks.iter().any(|(tag, _)| tag == b"SHEX"));

        let vs = build_hello_triangle_vs_dxbc();
        let vs_chunks = verify_dxbc_container(&vs).expect("vertex DXBC must verify");
        assert!(vs_chunks.iter().any(|(tag, _)| tag == b"ISGN"));
        assert!(vs_chunks.iter().any(|(tag, _)| tag == b"OSGN"));
        assert!(vs_chunks.iter().any(|(tag, _)| tag == b"SHEX"));

        let ps = build_hello_triangle_ps_dxbc();
        let ps_chunks = verify_dxbc_container(&ps).expect("pixel DXBC must verify");
        assert!(ps_chunks.iter().any(|(tag, _)| tag == b"ISGN"));
        assert!(ps_chunks.iter().any(|(tag, _)| tag == b"OSGN"));
        assert!(ps_chunks.iter().any(|(tag, _)| tag == b"SHEX"));

        // Flipping a payload byte must invalidate the DXBC MD5 checksum.
        let mut corrupted = cs.clone();
        let last = corrupted.len() - 1;
        corrupted[last] ^= 0xFF;
        assert!(verify_dxbc_container(&corrupted).is_err());

        // Walk each shader's SHEX token stream to verify exact instruction lengths and version.
        for (blob, expected_ver) in [
            (&cs, 0x0005_0051u32),
            (&vs, 0x0001_0050u32),
            (&ps, 0x0000_0050u32),
        ] {
            let chunk_count = u32::from_le_bytes(blob[28..32].try_into().unwrap()) as usize;
            let shex_off = (0..chunk_count)
                .map(|i| u32::from_le_bytes(blob[32 + i * 4..36 + i * 4].try_into().unwrap()) as usize)
                .find(|&off| &blob[off..off + 4] == b"SHEX")
                .expect("SHEX chunk must exist");
            let shex_size =
                u32::from_le_bytes(blob[shex_off + 4..shex_off + 8].try_into().unwrap()) as usize;
            let payload = &blob[shex_off + 8..shex_off + 8 + shex_size];
            let words: Vec<u32> = payload
                .chunks_exact(4)
                .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
            assert_eq!(words[0], expected_ver);
            assert_eq!(words[1] as usize, words.len());
            let mut pc = 2usize;
            let mut last_op = 0u32;
            while pc < words.len() {
                let tok = words[pc];
                last_op = tok & 0x7FF;
                let len = ((tok >> 24) & 0x7F) as usize;
                assert!(len >= 1, "instruction length must be >= 1");
                pc += len;
            }
            assert_eq!(pc, words.len(), "SHEX instruction stream must end cleanly");
            assert_eq!(last_op, OP_RET, "SHEX shader must terminate with ret");
        }
    }

    #[test]
    fn dxbc_checksum_covers_both_padding_branches_and_is_deterministic() {
        // Test < 56 mod 64 branch and >= 56 mod 64 branch.
        let small = vec![0x42u8; 40];
        let large_tail = vec![0x5Au8; 60];
        assert_eq!(compute_dxbc_checksum(&small), compute_dxbc_checksum(&small));
        assert_eq!(
            compute_dxbc_checksum(&large_tail),
            compute_dxbc_checksum(&large_tail)
        );
        assert_ne!(
            compute_dxbc_checksum(&small),
            compute_dxbc_checksum(&large_tail)
        );
    }

    #[test]
    fn compute_output_verification_accepts_exact_values_and_rejects_mismatches() {
        let valid: Vec<u32> = (0..COMPUTE_ELEMENT_COUNT)
            .map(expected_compute_value)
            .collect();
        assert!(verify_compute_output(&valid).is_ok());

        let mut bad = valid.clone();
        bad[7] ^= 1;
        let err = verify_compute_output(&bad).unwrap_err();
        assert!(err.contains("index 7"));

        assert!(verify_compute_output(&valid[..4]).is_err());
    }

    #[test]
    fn triangle_readback_verification_distinguishes_hit_miss_and_blank_frames() {
        let w = TRIANGLE_WIDTH as usize;
        let h = TRIANGLE_HEIGHT as usize;
        let row_pitch = 256usize; // D3D12_TEXTURE_DATA_PITCH_ALIGNMENT
        let mut fb = vec![0u8; h * row_pitch];

        // Fill entire framebuffer with clear color (blue).
        for y in 0..h {
            for x in 0..w {
                let off = y * row_pitch + x * 4;
                fb[off..off + 4].copy_from_slice(&TRIANGLE_CLEAR_U8);
            }
        }
        // Blank frame (no triangle pixels) must fail.
        assert!(verify_triangle_readback(&fb, TRIANGLE_WIDTH, TRIANGLE_HEIGHT, row_pitch).is_err());

        // Rasterize center patch with triangle fill color.
        for y in (h / 4)..(3 * h / 4) {
            for x in (w / 4)..(3 * w / 4) {
                let off = y * row_pitch + x * 4;
                fb[off..off + 4].copy_from_slice(&TRIANGLE_FILL_U8);
            }
        }
        let stats = verify_triangle_readback(&fb, TRIANGLE_WIDTH, TRIANGLE_HEIGHT, row_pitch)
            .expect("valid triangle frame must pass");
        assert_eq!(stats.center_rgba, TRIANGLE_FILL_U8);
        assert_eq!(stats.corner_rgba, TRIANGLE_CLEAR_U8);
        assert!(stats.triangle_pixel_count > 0);
        assert!(stats.clear_pixel_count > 0);

        // Corrupt corner clear pixel -> must fail.
        fb[2 * row_pitch + 2 * 4] = 255;
        assert!(verify_triangle_readback(&fb, TRIANGLE_WIDTH, TRIANGLE_HEIGHT, row_pitch).is_err());
    }

    #[test]
    fn json_report_and_testing_credit_calculation() {
        let report = QualificationReport {
            debug_layer_requested: true,
            debug_layer_enabled: true,
            adapter: Some(AdapterReport {
                name: "Qemu Lightning \"Venus\" GPU".into(),
                vendor_id: LIGHTNING_VENDOR_ID,
                device_id: LIGHTNING_DEVICE_ID,
                luid_high: 0,
                luid_low: 0x0001_0203,
                dedicated_video_memory_mb: 4096,
                umd_file_name: "C:\\Windows\\System32\\QemuLightningD3D12Bootstrap.dll".into(),
            }),
            feature_support: Some(FeatureSupportReport {
                highest_shader_model: 0x62,
                resource_binding_tier: 2,
                resource_heap_tier: 2,
                tiled_resources_tier: 1,
                uma: false,
                tile_based_renderer: false,
            }),
            tests: vec![
                TestResult {
                    name: TEST_ADAPTER_AND_DEVICE,
                    passed: true,
                    hresult: 0,
                    detail: "ok".into(),
                },
                TestResult {
                    name: TEST_FEATURE_SUPPORT,
                    passed: true,
                    hresult: 0,
                    detail: "ok".into(),
                },
                TestResult {
                    name: TEST_HELLO_COMPUTE,
                    passed: true,
                    hresult: 0,
                    detail: "ok".into(),
                },
                TestResult {
                    name: TEST_HELLO_TRIANGLE,
                    passed: true,
                    hresult: 0,
                    detail: "ok".into(),
                },
                TestResult {
                    name: TEST_HELLO_TEXTURE,
                    passed: true,
                    hresult: 0,
                    detail: "ok".into(),
                },
                TestResult {
                    name: TEST_MULTI_LIST_EXECUTE,
                    passed: true,
                    hresult: 0,
                    detail: "ok".into(),
                },
                TestResult {
                    name: TEST_DXGI_FLIP_SWAPCHAIN,
                    passed: true,
                    hresult: 0,
                    detail: "ok".into(),
                },
            ],
        };

        assert_eq!(report.testing_credit(), 100);
        assert!(report.all_passed());
        let json = report.to_json();
        assert!(json.contains("\"suite\": \"QemuLightningD3D12Qual\""));
        assert!(json.contains("\"testing_credit\": 100"));
        assert!(json.contains("\"highest_shader_model\": \"6.2\""));
        assert!(json.contains("Qemu Lightning \\\"Venus\\\" GPU"));
        assert!(json.contains("C:\\\\Windows\\\\System32\\\\QemuLightningD3D12Bootstrap.dll"));

        // Partial pass credit check
        let partial = QualificationReport {
            tests: vec![
                TestResult {
                    name: TEST_ADAPTER_AND_DEVICE,
                    passed: true,
                    hresult: 0,
                    detail: "ok".into(),
                },
                TestResult {
                    name: TEST_HELLO_COMPUTE,
                    passed: true,
                    hresult: 0,
                    detail: "ok".into(),
                },
                TestResult {
                    name: TEST_HELLO_TRIANGLE,
                    passed: false,
                    hresult: 0x8000_4005,
                    detail: "failed".into(),
                },
            ],
            ..report
        };
        assert_eq!(partial.testing_credit(), 35);
        assert!(!partial.all_passed());
    }

    #[test]
    fn hello_texture_upload_and_readback_verification() {
        let row_pitch = 256usize;
        let mut buf = vec![0u8; (TEXTURE_HEIGHT as usize) * row_pitch];
        fill_hello_texture_upload(&mut buf, TEXTURE_WIDTH, TEXTURE_HEIGHT, row_pitch);
        let texels = verify_hello_texture_readback(&buf, TEXTURE_WIDTH, TEXTURE_HEIGHT, row_pitch)
            .expect("exact 4-quadrant texture must verify");
        assert_eq!(texels, (TEXTURE_WIDTH * TEXTURE_HEIGHT) as usize);

        // Corrupt a single texel in bottom-right quadrant -> must fail.
        buf[12 * row_pitch + 12 * 4] ^= 0x01;
        let err = verify_hello_texture_readback(&buf, TEXTURE_WIDTH, TEXTURE_HEIGHT, row_pitch)
            .unwrap_err();
        assert!(err.contains("(12,12)"));
    }

    #[test]
    fn cli_parser_and_adapter_filter() {
        let opts = parse_cli_args([
            "QemuLightningD3D12Qual.exe",
            "--debug-layer",
            "--visible-window",
            "--json",
            "C:\\qual.json",
        ])
        .unwrap();
        assert!(opts.debug_layer);
        assert!(opts.visible_window);
        assert_eq!(opts.json_path, Some(PathBuf::from("C:\\qual.json")));

        assert!(parse_cli_args(["prog", "--json"]).is_err());
        assert!(parse_cli_args(["prog", "--bogus"]).is_err());

        assert!(is_lightning_hardware_adapter(0x1234, 0x11F1, 0, "Lightning"));
        assert!(!is_lightning_hardware_adapter(
            0x1234,
            0x11F1,
            DXGI_ADAPTER_FLAG_SOFTWARE,
            "Lightning WARP"
        ));
    }
}
