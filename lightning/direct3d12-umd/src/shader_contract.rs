//! Module: lightning.direct3d12_umd.shader_contract
//! Purpose: Define the private owned shader ABI shared by compiler and UMD loader.
//! Created: 2026-10-24
//! Architecture: Header generation uses these scalar layouts, limits and pin.
pub const VERSION: u32 = 1;
pub const MAX_INPUT: usize = 1 << 20;
pub const MAX_OUTPUT: usize = 8 << 20;
pub const MAX_RESULTS: usize = 32;
pub const OUTPUT_QUOTA: usize = 64 << 20;
pub const INVALID: i32 = 0x8007_0057u32 as i32;
pub const UNSUPPORTED: i32 = 0x8000_4002u32 as i32;
pub const FAIL: i32 = 0x8000_4005u32 as i32;
pub const NO_MEMORY: i32 = 0x8007_000eu32 as i32;
pub const COMPILER_COMMIT: [u8; 20] = [
    0xc9, 0x65, 0xc1, 0x35, 0x1f, 0xd6, 0x91, 0x5a, 0x65, 0xbb, 0x7f, 0x64, 0x73, 0x19, 0x53, 0x62,
    0x52, 0xa2, 0x4a, 0x93,
];
pub const SPIRV_OP_ENTRY_POINT: u32 = 15;
pub const SPIRV_OP_DECORATE: u32 = 71;
pub const SPIRV_OP_VARIABLE: u32 = 59;
pub const SPIRV_DECORATION_BINDING: u32 = 33;
pub const SPIRV_DECORATION_DESCRIPTOR_SET: u32 = 34;
pub const SPIRV_STORAGE_UNIFORM_CONSTANT: u32 = 0;
pub const SPIRV_STORAGE_UNIFORM: u32 = 2;
pub const SPIRV_STORAGE_PUSH_CONSTANT: u32 = 9;
pub const SPIRV_STORAGE_STORAGE_BUFFER: u32 = 12;
#[repr(C)]
pub struct ShaderAbi {
    pub version: u32,
    pub bytes: u32,
    pub input_limit: u32,
    pub output_limit: u32,
    pub result_limit: u32,
    pub stages: u32,
    pub native_ddi: u32,
    pub reserved: u32,
    pub compiler_commit: [u8; 20],
    pub alignment: u32,
}
#[repr(C)]
pub struct ShaderResult {
    pub version: u32,
    pub bytes: u32,
    pub token: u64,
    pub code_bytes: u64,
    pub stage: u32,
    pub reserved: u32,
}

pub const SPIRV_OP_CAPABILITY: u32 = 17;
pub const SPIRV_OP_EXTENSION: u32 = 10;
pub const SPIRV_CAPABILITY_SHADER: u32 = 1;
pub const SPIRV_CAPABILITY_GEOMETRY: u32 = 2;
pub const SPIRV_CAPABILITY_VERTEX_LAYER: u32 = 5254;
pub const SPIRV_BUILTIN_LAYER: u32 = 9;
pub const SPIRV_DECORATION_BUILTIN: u32 = 11;
pub const SPIRV_VERTEX_LAYER_EXTENSION: &[u8] = b"SPV_EXT_shader_viewport_index_layer\0";
pub const SPIRV_VERSION_1_0: u32 = 0x0001_0000;
pub const SPIRV_VERSION_1_6: u32 = 0x0001_0600;
pub const STAGES: u32 = 7;

pub const DXBC_FOURCC: u32 = 0x4342_5844; // "DXBC"
pub const DXIL_FOURCC: u32 = 0x4c49_5844; // "DXIL"
pub const ILDB_FOURCC: u32 = 0x4244_4c49; // "ILDB"
pub const LLVM_BITCODE_MAGIC: u32 = 0xdec0_4342; // "BC\xC0\xDE"
pub const DXBC_HEADER_BYTES: usize = 32;
pub const DXIL_PROGRAM_HEADER_BYTES: usize = 24;
pub const SHADER_MODEL_6_MAJOR: u32 = 6;
pub const SHADER_MODEL_6_MAX_MINOR: u32 = 2;

pub const SPIRV_CAPABILITY_DRAW_PARAMETERS: u32 = 4427;
pub const SPIRV_DRAW_PARAMETERS_EXTENSION: &[u8] = b"SPV_KHR_shader_draw_parameters\0\0";

pub const MIN_INPUT: usize = 32;
pub const STAGE_VERTEX: u32 = 0;
pub const STAGE_PIXEL: u32 = 1;
pub const STAGE_COMPUTE: u32 = 2;
// Additional stages are available only through the versioned native protocol.
pub const STAGE_GEOMETRY:u32=3;
pub const STAGE_HULL:u32=4;
pub const STAGE_DOMAIN:u32=5;
pub const SPIRV_EXECUTION_HULL:u32=1;
pub const SPIRV_EXECUTION_DOMAIN:u32=2;
pub const SPIRV_EXECUTION_GEOMETRY:u32=3;
pub const STAGE_INVALID: u32 = u32::MAX;
pub const SHADER_MODEL_MAJOR: u32 = 5;
pub const SHADER_MODEL_MINOR: u32 = 0;
pub const SHADER_MODEL_MAX_MINOR: u32 = 1;
pub const COMPILER_FLAG_REPLACED: u32 = 1;
pub const OBSERVATION_RESOURCE_OR_DOUBLE: u32 = 1;
pub const SSBO_ALIGNMENT: u32 = 16;
pub const SPIRV_MAGIC: u32 = 0x0723_0203;
pub const SPIRV_HEADER_WORDS: usize = 5;
pub const SPIRV_WORD_BYTES: usize = 4;
pub const SPIRV_WORD_COUNT_SHIFT: u32 = 16;
pub const SPIRV_OPCODE_MASK: u32 = 0xffff;
pub const SPIRV_EXECUTION_VERTEX: u32 = 0;
pub const SPIRV_EXECUTION_PIXEL: u32 = 4;
pub const SPIRV_EXECUTION_COMPUTE: u32 = 5;

// Official SPIR-V physical-buffer enums, independently asserted in the C adapter.
pub const SPIRV_CAPABILITY_PHYSICAL_STORAGE_BUFFER: u32 = 5347;
pub const SPIRV_CAPABILITY_SAMPLED_BUFFER: u32 = 46;
pub const SPIRV_CAPABILITY_IMAGE_BUFFER: u32 = 47;
pub const SPIRV_ADDRESS_PHYSICAL_STORAGE_BUFFER: u32 = 5348;
pub const SPIRV_PHYSICAL_STORAGE_BUFFER_EXTENSION: &[u8] = b"SPV_KHR_physical_storage_buffer\0";

// SPIR-V core capability, supported by Vulkan1.0 (fragment-only native policy).
pub const SPIRV_CAPABILITY_DERIVATIVE_CONTROL: u32 = 51;

/// Internal compiler/backend specialization, never a public capability.
pub const ALPHA_COVERAGE_SPEC_ID: u32 = 0x514c0001;
/// Rasterizer sample_info/sample_pos are specialized by the graphics pipeline.
pub const RASTERIZER_SAMPLE_COUNT_SPEC_ID: u32 = 0x514c0002;
#[allow(dead_code)] // Shared contract is also compiled by header-only generators.
#[derive(Clone, Copy)]
pub struct AlphaCoverageShape {
    pub entry: u32,
    pub output: u32,
    pub vector: u32,
    pub float: u32,
    pub boolean: u32,
    pub return_word: usize,
    pub annotation_word: usize,
    pub function_word: usize,
    pub specialization: u32,
}
#[allow(dead_code)] // Shared contract is also compiled by header-only generators.
pub(crate) fn spirv_definition(words: &[u32], id: u32, opcode: u32, result: usize) -> Option<&[u32]> {
    let mut found = None;
    let mut at = 5;
    while at < words.len() {
        let n = (words[at] >> 16) as usize;
        if n == 0 || n > words.len() - at {
            return None;
        }
        if words[at] & 65535 == opcode && n > result && words[at + result] == id {
            if found.is_some() {
                return None;
            }
            found = Some(&words[at..at + n]);
        }
        at += n;
    }
    found
}
/// Bounded proof of the real Fragment entry, output0 float4 and sole epilogue.
/// Early tests and dual-source output remain unsupported.
#[allow(dead_code)] // Shared contract is also compiled by header-only generators.
pub fn alpha_coverage_shape(words: &[u32], guarded: bool) -> Option<AlphaCoverageShape> {
    if words.len() < 5
        || words.len() > MAX_OUTPUT / 4
        || words[0] != SPIRV_MAGIC
        || words[3] == 0
        || words[3] > 0x3fffff
        || words[4] != 0
    {
        return None;
    }
    let mut s = AlphaCoverageShape {
        entry: 0,
        output: 0,
        vector: 0,
        float: 0,
        boolean: 0,
        return_word: 0,
        annotation_word: 0,
        function_word: 0,
        specialization: 0,
    };
    let mut candidates = [0u32; 64];
    let mut count = 0;
    let mut function = 0;
    let mut returns = 0;
    let mut specs = 0;
    let mut at = 5;
    while at < words.len() {
        let n = (words[at] >> 16) as usize;
        if n == 0 || n > words.len() - at {
            return None;
        }
        let w = &words[at..at + n];
        match w[0] & 65535 {
            15 => {
                if n < 5 || w[1] != 4 || s.entry != 0 || w[2] == 0 || w[2] >= words[3] {
                    return None;
                }
                s.entry = w[2];
            }
            16 if n >= 3 && w[2] == 9 => return None,
            20 => {
                if n != 2 || s.boolean != 0 {
                    return None;
                }
                s.boolean = w[1];
            }
            71 => {
                if n < 3 {
                    return None;
                }
                if w[2] == 30 && n == 4 && w[3] == 0 {
                    if count == 64 {
                        return None;
                    }
                    candidates[count] = w[1];
                    count += 1;
                }
                if w[2] == 1 && n == 4 && w[3] == ALPHA_COVERAGE_SPEC_ID {
                    specs += 1;
                    s.specialization = w[1];
                }
            }
            54 => {
                if n != 5 || function != 0 {
                    return None;
                }
                function = w[2];
                if s.function_word == 0 {
                    s.function_word = at;
                }
            }
            56 => {
                if n != 1 || function == 0 {
                    return None;
                }
                function = 0;
            }
            253 if function == s.entry && s.entry != 0 => {
                if n != 1 {
                    return None;
                }
                returns += 1;
                s.return_word = at;
            }
            254 if function == s.entry => return None,
            _ => {}
        }
        if s.annotation_word == 0 && matches!(w[0]&65535,19..=39|41..=52|59) {
            s.annotation_word = at;
        }
        at += n;
    }
    if function != 0
        || s.entry == 0
        || returns != 1
        || s.annotation_word == 0
        || s.function_word == 0
        || specs != u32::from(guarded)
    {
        return None;
    }
    for &id in &candidates[..count] {
        let Some(v) = spirv_definition(words, id, 59, 2) else {
            continue;
        };
        if v.len() < 4 || v[3] != 3 {
            continue;
        }
        if s.output != 0 || id == 0 || id >= words[3] {
            return None;
        }
        let p = spirv_definition(words, v[1], 32, 1)?;
        if p.len() != 4 || p[2] != 3 {
            return None;
        }
        let vec = spirv_definition(words, p[3], 23, 1)?;
        if vec.len() != 4 || vec[3] != 4 {
            return None;
        }
        let f = spirv_definition(words, vec[2], 22, 1)?;
        if f.len() != 3 || f[2] != 32 {
            return None;
        }
        s.output = id;
        s.vector = vec[1];
        s.float = f[1];
    }
    if s.output == 0 {
        return None;
    }
    let mut interface = false;
    at = 5;
    while at < words.len() {
        let n = (words[at] >> 16) as usize;
        let w = &words[at..at + n];
        if w[0] & 65535 == 15 {
            let mut end = 3;
            while end < n && !w[end].to_le_bytes().contains(&0) {
                end += 1;
            }
            if end == n {
                return None;
            }
            interface = w[end + 1..].contains(&s.output);
        }
        if w[0] & 65535 == 71
            && n >= 3
            && w[1] == s.output
            && (w[2] == 11 || (w[2] == 32 && (n != 4 || w[3] != 0)))
        {
            return None;
        }
        at += n;
    }
    if interface { Some(s) } else { None }
}
#[allow(dead_code)] // Shared contract is also compiled by header-only generators.
pub fn alpha_coverage_epilogue(s: AlphaCoverageShape, b: u32, t: u32) -> [u32; 30] {
    [
        0x4003d,
        s.vector,
        b + 2,
        s.output,
        0x50051,
        s.float,
        b + 3,
        b + 2,
        3,
        0x4009c,
        t,
        b + 4,
        b + 3,
        0x500a7,
        t,
        b + 5,
        b + 1,
        b + 4,
        0x300f7,
        b + 7,
        0,
        0x400fa,
        b + 5,
        b + 6,
        b + 7,
        0x200f8,
        b + 6,
        0x100fc,
        0x200f8,
        b + 7,
    ]
}
/// Re-prove module-owned IR rather than trusting metadata. Fresh IDs are private;
/// no external instruction can branch past the guard or redefine its values.
#[allow(dead_code)] // Shared contract is also compiled by header-only generators.
pub fn alpha_coverage_guarded(words: &[u32]) -> bool {
    let Some(s) = alpha_coverage_shape(words, true) else {
        return false;
    };
    if words[3] < 9 || s.return_word < 35 || s.boolean == 0 {
        return false;
    }
    let b = words[3] - 8;
    if s.specialization != b + 1 {
        return false;
    }
    let Some(spec) = spirv_definition(words, b + 1, 49, 2) else {
        return false;
    };
    if spec != [0x30031, s.boolean, b + 1] {
        return false;
    }
    let start = s.return_word - 30;
    if words[start..s.return_word] != alpha_coverage_epilogue(s, b, s.boolean) {
        return false;
    }
    let mut at = 5;
    while at < words.len() {
        let n = (words[at] >> 16) as usize;
        if at >= start && at < s.return_word {
            at += n;
            continue;
        }
        let w = &words[at..at + n];
        let op = w[0] & 65535;
        let allowed = (op == 71 && w == [0x40047, b + 1, 1, ALPHA_COVERAGE_SPEC_ID])
            || (op == 49 && w == spec)
            || (op == 20 && w == [0x20014, b] && s.boolean == b);
        if !allowed && spirv_references_ids(w, b, 8) {
            return false;
        }
        at += n;
    }
    true
}

/// Borrow compiler-copied bytes only during actual module creation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_alpha_guarded_spirv(words: *const u32, bytes: usize) -> u8 {
    if words.is_null()
        || bytes < 20
        || bytes > MAX_OUTPUT
        || bytes % 4 != 0
        || (words as usize) % 4 != 0
    {
        return 0;
    }
    u8::from(alpha_coverage_guarded(unsafe {
        core::slice::from_raw_parts(words, bytes / 4)
    }))
}

#[allow(dead_code)]
fn spirv_references_ids(w: &[u32], base: u32, count: u32) -> bool {
    let op = w[0] & 65535;
    let mut entry_interface = 3;
    if op == 15 {
        while entry_interface < w.len() && !w[entry_interface].to_le_bytes().contains(&0) {
            entry_interface += 1;
        }
        entry_interface += 1;
    }
    for i in 1..w.len() {
        let reference = match op {
            2 | 4 | 10 | 14 | 17 => false,
            3 => i == 3,
            5 | 6 | 7 | 11 | 19 | 20 | 21 | 22 | 26 | 31 => i == 1,
            12 => i != 4,
            15 => i == 2 || i >= entry_interface,
            16 | 71 | 72 => i == 1,
            23 | 24 => i <= 2,
            25 => i <= 2,
            32 => i != 2,
            41 | 42 | 43 | 46 | 48 | 49 | 50 => i <= 2,
            54 => i != 3,
            59 => i != 3,
            61 => i <= 3,
            62 => i <= 2,
            79 => i <= 4,
            81 => i <= 3,
            82 => i <= 4,
            246 => i <= 2,
            247 => i == 1,
            250 => i <= 3,
            251 => i <= 2 || i % 2 == 0,
            _ => true,
        };
        if reference && w[i] >= base && w[i] < base + count {
            return true;
        }
    }

    false
}

/// The ordinary entry retains its exact source interface; the private point
/// entry adds PointSize1. Both wrappers call the unchanged application body.
#[allow(dead_code)]
pub const POINT_ENTRY_NAME: &[u8] = b"ql_point\0";
#[allow(dead_code)]
pub const POINT_ENTRY_WORDS: [u32; 3] = [0x705f6c71, 0x746e696f, 0];
#[allow(dead_code)]
#[derive(Clone, Copy)]
pub struct PointSizeShape {
    pub entry: u32,
    pub entry_word: usize,
    pub entry_words: usize,
    pub float: u32,
    pub pointer: u32,
    pub variable: u32,
    pub annotation_word: usize,
    pub function_word: usize,
    pub return_word: usize,
    pub void_type: u32,
    pub function_type: u32,
}
#[allow(dead_code)]
pub fn point_size_wrappers(entry: u32, void_type: u32, function_type: u32, b: u32) -> [u32; 29] {
    [
        0x50036,
        void_type,
        b + 3,
        0,
        function_type,
        0x200f8,
        b + 4,
        0x40039,
        void_type,
        b + 5,
        entry,
        0x100fd,
        0x10038,
        0x50036,
        void_type,
        b + 6,
        0,
        function_type,
        0x200f8,
        b + 7,
        0x40039,
        void_type,
        b + 8,
        entry,
        0x3003e,
        b + 2,
        b + 1,
        0x100fd,
        0x10038,
    ]
}
#[allow(dead_code)]
fn point_module_header(words: &[u32]) -> bool {
    words.len() >= 5
        && words.len() <= MAX_OUTPUT / 4
        && words[0] == SPIRV_MAGIC
        && valid_spirv_version_vk13(words[1])
        && words[3] > 0
        && words[3] <= 0x3fffff
        && words[4] == 0
}
#[allow(dead_code)]
pub fn point_size_shape(words: &[u32], guarded: bool) -> Option<PointSizeShape> {
    if guarded {
        return point_size_inspect(words);
    }
    if !point_module_header(words) {
        return None;
    }
    let mut s = PointSizeShape {
        entry: 0,
        entry_word: 0,
        entry_words: 0,
        float: 0,
        pointer: 0,
        variable: 0,
        annotation_word: 0,
        function_word: 0,
        return_word: 0,
        void_type: 0,
        function_type: 0,
    };
    let mut function = 0;
    let mut returns = 0;
    let mut at = 5;
    while at < words.len() {
        let n = (words[at] >> 16) as usize;
        if n == 0 || n > words.len() - at {
            return None;
        }
        let w = &words[at..at + n];
        match w[0] & 65535 {
            15 => {
                if n < 5
                    || n >= 65534
                    || w[1] != 0
                    || s.entry != 0
                    || w[2] == 0
                    || w[2] >= words[3]
                    || w[3] != 0x6e69616d
                    || w[4] != 0
                {
                    return None;
                }
                s.entry = w[2];
                s.entry_word = at;
                s.entry_words = n;
            }
            // Relocating entry-specific modes requires a separate policy.
            // The loader preserves the older ordinary module when refused.
            16 | 331 => return None,
            22 => {
                if n != 3 {
                    return None;
                }
                if w[2] == 32 {
                    if s.float != 0 {
                        return None;
                    }
                    s.float = w[1];
                }
            }
            32 => {
                if n != 4 {
                    return None;
                }
                if w[2] == 3 && s.float != 0 && w[3] == s.float && s.pointer == 0 {
                    s.pointer = w[1];
                }
            }
            71 => {
                if n < 3 {
                    return None;
                }
                if n == 4 && w[2] == 11 && w[3] == 1 {
                    return None;
                }
            }
            72 => {
                if n >= 5 && w[3] == 11 && w[4] == 1 {
                    return None;
                }
            }
            54 => {
                if n != 5 || function != 0 {
                    return None;
                }
                function = w[2];
                if s.function_word == 0 {
                    s.function_word = at;
                }
                if function == s.entry {
                    s.void_type = w[1];
                    s.function_type = w[4];
                }
            }
            56 => {
                if n != 1 || function == 0 {
                    return None;
                }
                function = 0;
            }
            253 if function == s.entry && s.entry != 0 => {
                if n != 1 {
                    return None;
                }
                returns += 1;
                s.return_word = at;
            }
            254 if function == s.entry => return None,
            _ => {}
        }
        if s.annotation_word == 0 && matches!(w[0]&65535,19..=39|41..=52|59) {
            s.annotation_word = at;
        }
        at += n;
    }
    if function != 0
        || s.entry == 0
        || s.float == 0
        || s.float >= words[3]
        || returns != 1
        || s.annotation_word == 0
        || s.function_word == 0
    {
        return None;
    }
    if spirv_definition(words, s.void_type, 19, 1)? != [0x20013, s.void_type]
        || spirv_definition(words, s.function_type, 33, 1)?
            != [0x30021, s.function_type, s.void_type]
    {
        return None;
    }
    Some(s)
}
#[allow(dead_code)]
fn point_size_inspect(words: &[u32]) -> Option<PointSizeShape> {
    if !point_module_header(words) || words[3] < 10 || words.len() < 34 {
        return None;
    }
    let b = words[3] - 9;
    let wrappers = words.len() - 29;
    let void_type = words[wrappers + 1];
    let function_type = words[wrappers + 4];
    let entry = words[wrappers + 10];
    if entry == 0
        || entry >= b
        || void_type == 0
        || void_type >= b
        || function_type == 0
        || function_type >= b
        || words[wrappers..] != point_size_wrappers(entry, void_type, function_type, b)
    {
        return None;
    }
    if spirv_definition(words, void_type, 19, 1)? != [0x20013, void_type]
        || spirv_definition(words, function_type, 33, 1)? != [0x30021, function_type, void_type]
    {
        return None;
    }
    let helper = spirv_definition(words, entry, 54, 2)?;
    if helper.len() != 5 || helper[1] != void_type || helper[4] != function_type {
        return None;
    }
    let mut main_entry = 0;
    let mut point_entry = 0;
    let mut decorations = 0;
    let mut float = 0;
    let mut function = 0;
    let mut return_word = 0;
    let mut returns = 0;
    let mut function_word = 0;
    let mut annotation_word = 0;
    let mut at = 5;
    while at < words.len() {
        let n = (words[at] >> 16) as usize;
        if n == 0 || n > words.len() - at {
            return None;
        }
        let w = &words[at..at + n];
        match w[0] & 65535 {
            15 => {
                if n < 5 || w[1] != 0 {
                    return None;
                }
                if w[2] == b + 3 && w[3] == 0x6e69616d && w[4] == 0 {
                    if main_entry != 0 {
                        return None;
                    }
                    main_entry = at;
                } else if n >= 7 && w[2] == b + 6 && w[3..6] == POINT_ENTRY_WORDS {
                    if point_entry != 0 {
                        return None;
                    }
                    point_entry = at;
                } else {
                    return None;
                }
            }
            22 => {
                if n != 3 {
                    return None;
                }
                if w[2] == 32 {
                    if float != 0 {
                        return None;
                    }
                    float = w[1];
                }
            }
            71 => {
                if n < 3 {
                    return None;
                }
                if n == 4 && w[2] == 11 && w[3] == 1 {
                    if w[1] != b + 2 {
                        return None;
                    }
                    decorations += 1;
                }
            }
            72 => {
                if n >= 5 && w[3] == 11 && w[4] == 1 {
                    return None;
                }
            }
            54 => {
                if n != 5 || function != 0 {
                    return None;
                }
                function = w[2];
                if function_word == 0 {
                    function_word = at;
                }
            }
            56 => {
                if n != 1 || function == 0 {
                    return None;
                }
                function = 0;
            }
            253 if function == entry => {
                if n != 1 {
                    return None;
                }
                return_word = at;
                returns += 1;
            }
            254 if function == entry => return None,
            _ => {}
        }
        if annotation_word == 0 && matches!(w[0]&65535,19..=39|41..=52|59) {
            annotation_word = at;
        }
        at += n;
    }
    if function != 0
        || main_entry == 0
        || point_entry == 0
        || float == 0
        || float >= b
        || decorations != 1
        || returns != 1
    {
        return None;
    }
    let main_n = (words[main_entry] >> 16) as usize;
    let point_n = (words[point_entry] >> 16) as usize;
    if point_n != main_n + 2
        || words[point_entry + 6..point_entry + point_n - 1]
            != words[main_entry + 5..main_entry + main_n]
        || words[point_entry + point_n - 1] != b + 2
        || words[main_entry + 5..main_entry + main_n]
            .iter()
            .any(|id| *id == 0 || *id >= b)
    {
        return None;
    }
    let variable = spirv_definition(words, b + 2, 59, 2)?;
    if variable.len() != 4 || variable[3] != 3 {
        return None;
    }
    let pointer = variable[1];
    if pointer > b {
        return None;
    }
    if spirv_definition(words, pointer, 32, 1)? != [0x40020, pointer, 3, float]
        || spirv_definition(words, b + 1, 43, 2)? != [0x4002b, float, b + 1, 0x3f800000]
    {
        return None;
    }
    at = 5;
    while at < words.len() {
        let n = (words[at] >> 16) as usize;
        let w = &words[at..at + n];
        let op = w[0] & 65535;
        let allowed = at == main_entry
            || at == point_entry
            || at >= wrappers
            || (op == 71 && w == [0x40047, b + 2, 11, 1])
            || (op == 43 && w == [0x4002b, float, b + 1, 0x3f800000])
            || (op == 59 && w == [0x4003b, pointer, b + 2, 3])
            || (op == 32 && pointer == b && w == [0x40020, b, 3, float]);
        if !allowed && spirv_references_ids(w, b, 9) {
            return None;
        }
        at += n;
    }
    Some(PointSizeShape {
        entry,
        entry_word: main_entry,
        entry_words: main_n,
        float,
        pointer,
        variable: b + 2,
        annotation_word,
        function_word,
        return_word,
        void_type,
        function_type,
    })
}
#[allow(dead_code)]
pub fn point_size_one(words: &[u32]) -> bool {
    point_size_inspect(words).is_some()
}
#[allow(dead_code)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_point_size_one_spirv(
    words: *const u32,
    bytes: usize,
) -> u8 {
    if words.is_null()
        || bytes < 20
        || bytes > MAX_OUTPUT
        || bytes % 4 != 0
        || (words as usize) % 4 != 0
    {
        return 0;
    }
    u8::from(point_size_one(unsafe {
        core::slice::from_raw_parts(words, bytes / 4)
    }))
}

#[allow(dead_code)]
fn shader_scalar32(words: &[u32], id: u32) -> bool {
    if let Some(t) = spirv_definition(words, id, 22, 1) {
        return t == [0x30016, id, 32];
    }
    if let Some(t) = spirv_definition(words, id, 21, 1) {
        return t.len() == 4 && t[2] == 32 && t[3] <= 1;
    }
    false
}
/// Pack actual declared output component count and location extent. Built-ins
/// contribute components while user variables additionally consume locations.
/// Unknown composite output classes fail closed, never inventing a limit.
fn shader_interface_budget_kind(words:&[u32],point:bool,input:bool,patch:bool)->Option<(u32,u32)>{
    if !point_module_header(words) {
        return None;
    }
    let mut at = 5;
    let mut interface = None;let mut execution=0;
    while at < words.len() {
        let n = (words[at] >> 16) as usize;
        if n == 0 || n > words.len() - at {
            return None;
        }
        let w = &words[at..at + n];
        if w[0] & 65535 == 15 && n >= 5 && matches!(w[1],0|1|2|3) {
            execution=w[1];
            let start = if !point && w[3] == 0x6e69616d && w[4] == 0 {
                5
            } else if point && n >= 7 && w[3..6] == POINT_ENTRY_WORDS {
                6
            } else {
                0
            };
            if start != 0 {
                if interface.is_some() {
                    return None;
                }
                interface = Some(&w[start..]);
            }
        }
        at += n;
    }
    let ids = interface?;
    if ids.len() > 128 {
        return None;
    }
    let mut components = 0u32;
    let mut extent = 0u32;
    for (i, &id) in ids.iter().enumerate() {
        if id == 0 || id >= words[3] || ids[..i].contains(&id) {
            return None;
        }
        let v = spirv_definition(words, id, 59, 2)?;
        if v.len() < 4 {
            return None;
        }
        let storage=if input {1}else{3};
        if v[3] != storage {
            continue;
        }
        let pointer = spirv_definition(words, v[1], 32, 1)?;
        if pointer.len() != 4 || pointer[2] != storage {
            return None;
        }
        let tessellation=matches!(execution,1|2);
        let mut is_patch=false;let mut decoration=5;
        while decoration<words.len(){let n=(words[decoration]>>16)as usize;let w=&words[decoration..decoration+n];if w[0]&65535==71 && n==3 && w[1]==id && w[2]==15{is_patch=true;}decoration+=n;}
        if (tessellation && is_patch!=patch) || (!tessellation && patch){continue;}
        let mut ty = pointer[3];
        if !is_patch && ((input && matches!(execution,1|2|3)) || (!input && execution==1)) {
            if let Some(array)=spirv_definition(words,ty,28,1){if array.len()!=4{return None;}ty=array[2];}
        }
        let mut factor=1u32;
        if !is_patch && spirv_definition(words,ty,28,1).is_some(){
            let mut distance=false;let mut at=5;
            while at<words.len(){let n=(words[at]>>16)as usize;let w=&words[at..at+n];
                if w[0]&65535==71 && n==4 && w[1]==id && w[2]==11 && matches!(w[3],3|4){distance=true;}
                at+=n;
            }
            if distance{let array=spirv_definition(words,ty,28,1)?;if array.len()!=4{return None;}
                let length=spirv_definition(words,array[3],43,2)?;if length.len()!=4 || !(1..=8).contains(&length[3]){return None;}
                let scalar=spirv_definition(words,array[2],22,1)?;if scalar.len()!=3 || scalar[2]!=32{return None;}
                factor=length[3];ty=array[2];
            }
        }
        if is_patch {if let Some(array)=spirv_definition(words,ty,28,1){if array.len()!=4{return None;}let length=spirv_definition(words,array[3],43,2)?;if length.len()!=4 || length[3]==0 || length[3]>128{return None;}factor=length[3];ty=array[2];}}
        let count = factor.checked_mul(if shader_scalar32(words, ty) {
            1
        } else {
            let t = spirv_definition(words, ty, 23, 1)?;
            if t.len() != 4 || !(2..=4).contains(&t[3]) || !shader_scalar32(words, t[2]) {
                return None;
            }
            t[3]
        })?;
        components = components.checked_add(count)?;
        let mut location = None;
        let mut builtin = false;
        let mut component = 0u32;
        at = 5;
        while at < words.len() {
            let n = (words[at] >> 16) as usize;
            let w = &words[at..at + n];
            if w[0] & 65535 == 71 && n >= 3 && w[1] == id {
                match w[2] {
                    30 => {
                        if n != 4 || location.is_some() {
                            return None;
                        }
                        location = Some(w[3]);
                    }
                    31 => {
                        if n != 4 || w[3] > 3 {
                            return None;
                        }
                        component = w[3];
                    }
                    11 => {
                        if n != 4 || builtin {
                            return None;
                        }
                        builtin = true;
                    }
                    _ => {}
                }
            }
            at += n;
        }
        if builtin {
            if location.is_some() || component != 0 {
                return None;
            }
        } else {
            let location = location?;
            if component + count > 4 {
                return None;
            }
            let end = location.checked_mul(4)?.checked_add(component + count)?;
            extent = extent.max(end);
        }
    }
    Some((components, extent))
}
#[allow(dead_code)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_shader_output_budget(
    words: *const u32,
    bytes: usize,
    point: u32,
) -> u64 {
    if words.is_null()
        || bytes < 20
        || bytes > MAX_OUTPUT
        || bytes % 4 != 0
        || (words as usize) % 4 != 0
        || point > 1
    {
        return u64::MAX;
    }
    match shader_interface_budget_kind(
        unsafe { core::slice::from_raw_parts(words, bytes / 4) },
        point != 0,
        false,
        false,
    ) {
        Some((count, extent)) => u64::from(count) | (u64::from(extent) << 32),
        None => u64::MAX,
    }
}

#[allow(dead_code)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_shader_input_budget(words:*const u32,bytes:usize)->u64 {
    if words.is_null() || bytes<20 || bytes>MAX_OUTPUT || bytes%4!=0 || (words as usize)%4!=0{return u64::MAX;}
    match shader_interface_budget_kind(unsafe{core::slice::from_raw_parts(words,bytes/4)},false,true,false){
        Some((count,extent))=>u64::from(count)|(u64::from(extent)<<32),None=>u64::MAX,
    }
}
pub const SPIRV_CAPABILITY_IMAGE_QUERY: u32 = 50;

#[allow(dead_code)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_tessellation_patch_budget(words:*const u32,bytes:usize)->u64{
 if words.is_null() || bytes<20 || bytes>MAX_OUTPUT || bytes%4!=0 || (words as usize)%4!=0{return u64::MAX;}
 match shader_interface_budget_kind(unsafe{core::slice::from_raw_parts(words,bytes/4)},false,false,true){Some((count,extent))=>u64::from(count)|(u64::from(extent)<<32),None=>u64::MAX}
}

#[allow(dead_code)]
pub(crate) fn shader_vector32_shape(words:&[u32],ty:u32)->Option<(u32,u32)>{
 if shader_scalar32(words,ty){return Some((ty,1));}
 let vector=spirv_definition(words,ty,23,1)?;if vector.len()!=4 || !(2..=4).contains(&vector[3]) || !shader_scalar32(words,vector[2]){return None;}Some((vector[2],vector[3]))
}
#[allow(dead_code)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_stream_output_budget(words:*const u32,bytes:usize,output:*mut u32)->u8{
 if words.is_null() || output.is_null() || bytes<20 || bytes>MAX_OUTPUT || bytes%4!=0 || (words as usize)%4!=0{return 0;}
 let words=unsafe{core::slice::from_raw_parts(words,bytes/4)};let result=(||->Option<[u32;6]>{
  if !point_module_header(words){return None;}let mut out=[0u32;6];let mut at=5;
  while at<words.len(){let n=(words[at]>>16)as usize;if n==0 || n>words.len()-at{return None;}let w=&words[at..at+n];
   if n==4 && w[0]&65535==71 && w[2]==36 {let id=w[1];let slot=w[3];if slot>=4{return None;}
    let var=spirv_definition(words,id,59,2)?;if var.len()!=4 || var[3]!=3{return None;}let ptr=spirv_definition(words,var[1],32,1)?;if ptr.len()!=4 || ptr[2]!=3{return None;}
    let (_,count)=shader_vector32_shape(words,ptr[3])?;let mut offset=None;let mut stride=None;let mut decoration=5;
    while decoration<words.len(){let n=(words[decoration]>>16)as usize;if n==0 || n>words.len()-decoration{return None;}let d=&words[decoration..decoration+n];if n==4 && d[0]&65535==71 && d[1]==id {if d[2]==35{offset=Some(d[3]);}if d[2]==37{stride=Some(d[3]);}}decoration+=n;}
    let end=offset?.checked_add(count*4)?;let stride=stride?;if end>stride{return None;}out[slot as usize]=out[slot as usize].max(end);out[4]=out[4].max(stride);out[5]|=1<<slot;
   }at+=n;
  }Some(out)
 })();if let Some(result)=result{unsafe{core::ptr::copy_nonoverlapping(result.as_ptr(),output,6)};1}else{0}
}

#[path="shader_descriptor_packing.rs"]
mod descriptor_packing;
#[path="shader_stage_io.rs"]
mod stage_io;

/// Remap only fragment output location1 to location0/index1 for dual-source
/// blending. Inputs,all instructions and resource/bounds metadata stay intact.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_dual_source_spirv(
    source:*const u32,bytes:usize,output:*mut u32,capacity:usize,written:*mut usize,
)->i32 {
    if source.is_null() || output.is_null() || written.is_null() || bytes<20 || bytes>MAX_OUTPUT ||
        bytes%4!=0 || capacity%4!=0 || source as usize%4!=0 || output as usize%4!=0 {return INVALID;}
    let words=unsafe{core::slice::from_raw_parts(source,bytes/4)};
    if words[0]!=SPIRV_MAGIC || words[3]==0 || words[4]!=0{return INVALID;}
    let mut secondary=[0u32;32];let mut locations=[0usize;32];let mut indices=[usize::MAX;32];
    let mut count=0usize;let mut primary=false;let mut fragment=false;let mut insert=words.len();let mut at=5;
    while at<words.len(){
        let n=(words[at]>>16)as usize;let op=words[at]&65535;
        if n==0 || n>words.len()-at{return INVALID;}
        let w=&words[at..at+n];
        if op==15 && n>=4 && w[1]==4{fragment=true;}
        if insert==words.len() && (19..=39).contains(&op){insert=at;}
        if op==71 && n==4 && w[2]==30 {
            if spirv_definition(words,w[1],59,2).is_some_and(|v|v.len()>=4 && v[3]==3){
                if w[3]==0{primary=true;}
                if w[3]==1{
                    if count==secondary.len() || secondary[..count].contains(&w[1]){return UNSUPPORTED;}
                    secondary[count]=w[1];locations[count]=at;count+=1;
                }
            }
        }
        at+=n;
    }
    if !fragment || !primary || count==0 || insert==words.len(){return UNSUPPORTED;}
    at=5;
    while at<words.len(){
        let n=(words[at]>>16)as usize;let w=&words[at..at+n];
        if w[0]&65535==71 && n==4 && w[2]==32 {
            if let Some(i)=secondary[..count].iter().position(|id|*id==w[1]){
                if indices[i]!=usize::MAX || w[3]>1{return UNSUPPORTED;}
                indices[i]=at;
            }
        }
        at+=n;
    }
    let additions=indices[..count].iter().filter(|offset|**offset==usize::MAX).count()*4;
    let required=bytes+additions*4;
    if required>capacity || required>MAX_OUTPUT{return INVALID;}
    let source_end=(source as usize).checked_add(bytes);let output_end=(output as usize).checked_add(required);
    if source_end.is_none() || output_end.is_none() ||
        ((source as usize)<output_end.unwrap() && (output as usize)<source_end.unwrap()){return INVALID;}
    let out=unsafe{core::slice::from_raw_parts_mut(output,required/4)};
    out[..insert].copy_from_slice(&words[..insert]);let mut cursor=insert;
    for i in 0..count{if indices[i]==usize::MAX{
        out[cursor..cursor+4].copy_from_slice(&[(4<<16)|71,secondary[i],32,1]);cursor+=4;
    }}
    out[cursor..].copy_from_slice(&words[insert..]);
    for i in 0..count{
        let location=locations[i]+if locations[i]>=insert{additions}else{0};out[location+3]=0;
        if indices[i]!=usize::MAX{let index=indices[i]+if indices[i]>=insert{additions}else{0};out[index+3]=1;}
    }
    unsafe{written.write(required)};0
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxilContainerInfo {
    pub stage: u32,
    pub major: u32,
    pub minor: u32,
    pub total_bytes: u32,
    pub dxil_version: u32,
    pub bitcode_bytes: u32,
}

#[allow(dead_code)]
pub const fn stage_from_program_kind(kind: u32) -> u32 {
    match kind {
        0 => STAGE_PIXEL,
        1 => STAGE_VERTEX,
        2 => STAGE_GEOMETRY,
        3 => STAGE_HULL,
        4 => STAGE_DOMAIN,
        5 => STAGE_COMPUTE,
        _ => STAGE_INVALID,
    }
}

#[allow(dead_code)]
pub const fn valid_spirv_version_vk13(version: u32) -> bool {
    version >= SPIRV_VERSION_1_0
        && version <= SPIRV_VERSION_1_6
        && (version & 0xffff_00ff) == 0x0001_0000
}

#[allow(dead_code)]
pub const fn supported_shader_model(major: u32, minor: u32, stage: u32) -> bool {
    let valid_stage = matches!(
        stage,
        STAGE_VERTEX
            | STAGE_PIXEL
            | STAGE_COMPUTE
            | STAGE_GEOMETRY
            | STAGE_HULL
            | STAGE_DOMAIN
    );
    if !valid_stage {
        return false;
    }
    (major == SHADER_MODEL_MAJOR && minor >= SHADER_MODEL_MINOR && minor <= SHADER_MODEL_MAX_MINOR)
        || (major == SHADER_MODEL_6_MAJOR && minor <= SHADER_MODEL_6_MAX_MINOR)
        || (major == 4
            && minor == 0
            && matches!(stage, STAGE_VERTEX | STAGE_PIXEL | STAGE_GEOMETRY))
}

#[inline]
fn le_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let slice = bytes.get(offset..end)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// True if `bytes` starts with a DXBC container header (`"DXBC"`).
#[allow(dead_code)]
pub fn is_dxbc_container(bytes: &[u8]) -> bool {
    bytes.len() >= DXBC_HEADER_BYTES && le_u32(bytes, 0) == Some(DXBC_FOURCC)
}

/// Parse and validate a DXBC container carrying a `DXIL` (or `ILDB`) chunk.
/// Validates container header, chunk offset table, `DxilProgramHeader`, stage
/// kind (`VS | PS | GS | HS | DS | CS`), and LLVM bitcode magic (`BC\xC0\xDE`).
#[allow(dead_code)]
pub fn parse_dxil_container(bytes: &[u8]) -> Option<DxilContainerInfo> {
    if bytes.len() < DXBC_HEADER_BYTES || bytes.len() > MAX_INPUT {
        return None;
    }
    if le_u32(bytes, 0)? != DXBC_FOURCC || le_u32(bytes, 20)? != 1 {
        return None;
    }
    let total_bytes = le_u32(bytes, 24)?;
    let total = total_bytes as usize;
    if total < DXBC_HEADER_BYTES || total > bytes.len() || total % 4 != 0 {
        return None;
    }
    let chunk_count = le_u32(bytes, 28)? as usize;
    let table_end = DXBC_HEADER_BYTES.checked_add(chunk_count.checked_mul(4)?)?;
    if table_end > total {
        return None;
    }
    for i in 0..chunk_count {
        let offset = le_u32(bytes, DXBC_HEADER_BYTES + i * 4)? as usize;
        if offset < table_end || offset % 4 != 0 {
            return None;
        }
        let payload_start = offset.checked_add(8)?;
        if payload_start > total {
            return None;
        }
        let fourcc = le_u32(bytes, offset)?;
        let chunk_size = le_u32(bytes, offset + 4)? as usize;
        let payload_end = payload_start.checked_add(chunk_size)?;
        if payload_end > total {
            return None;
        }
        if fourcc != DXIL_FOURCC && fourcc != ILDB_FOURCC {
            continue;
        }
        if chunk_size < DXIL_PROGRAM_HEADER_BYTES {
            return None;
        }
        let program_version = le_u32(bytes, payload_start)?;
        let size_in_u32 = le_u32(bytes, payload_start + 4)? as usize;
        let dxil_magic = le_u32(bytes, payload_start + 8)?;
        let dxil_version = le_u32(bytes, payload_start + 12)?;
        let bitcode_offset = le_u32(bytes, payload_start + 16)? as usize;
        let bitcode_size = le_u32(bytes, payload_start + 20)?;
        if dxil_magic != DXIL_FOURCC
            || size_in_u32 < DXIL_PROGRAM_HEADER_BYTES / 4
            || size_in_u32.checked_mul(4)? > chunk_size
            || bitcode_offset < 16
            || bitcode_size < 4
        {
            return None;
        }
        // BitcodeOffset is relative to DxilMagic (offset +8 inside the chunk payload).
        let bitcode_start = payload_start.checked_add(8)?.checked_add(bitcode_offset)?;
        let bitcode_end = bitcode_start.checked_add(bitcode_size as usize)?;
        if bitcode_end > payload_end {
            return None;
        }
        if le_u32(bytes, bitcode_start)? != LLVM_BITCODE_MAGIC {
            return None;
        }
        let stage = stage_from_program_kind(program_version >> 16);
        if stage == STAGE_INVALID {
            return None;
        }
        let major = (program_version >> 4) & 0xf;
        let minor = program_version & 0xf;
        return Some(DxilContainerInfo {
            stage,
            major,
            minor,
            total_bytes,
            dxil_version,
            bitcode_bytes: bitcode_size,
        });
    }
    None
}

#[allow(dead_code)]
pub fn is_dxil_container(bytes: &[u8]) -> bool {
    parse_dxil_container(bytes).is_some()
}

/// C-callable DXIL container probe shared by `native_shaders_abi.c`,
/// `shader_platform.c`, and `shader_native_platform.c`.
#[allow(dead_code)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_dxil_probe_bytes(
    bytes: *const u8,
    size: usize,
    stage: *mut u32,
    major: *mut u32,
    minor: *mut u32,
) -> u8 {
    if bytes.is_null() || size < DXBC_HEADER_BYTES || size > MAX_INPUT {
        return 0;
    }
    let slice = unsafe { core::slice::from_raw_parts(bytes, size) };
    let Some(info) = parse_dxil_container(slice) else {
        return 0;
    };
    if !stage.is_null() {
        unsafe { stage.write(info.stage) };
    }
    if !major.is_null() {
        unsafe { major.write(info.major) };
    }
    if !minor.is_null() {
        unsafe { minor.write(info.minor) };
    }
    1
}

/// Probe either a DXBC+DXIL container or a raw SM4/5 tokenized shader header.
/// Validates SM 6.0..=6.2 for DXIL containers and returns the stage and DWORD
/// count so `native_shaders_abi.c` stays a thin WDK bridge with no policy logic.
#[allow(dead_code)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_shader_code_probe(
    code: *const u32,
    out_stage: *mut u32,
    out_count: *mut u32,
) -> u8 {
    if code.is_null() || (code as usize) % 4 != 0 {
        return 0;
    }
    let word0 = unsafe { code.read() };
    let (stage, count) = if word0 == DXBC_FOURCC {
        let total_bytes = unsafe { code.add(6).read() } as usize;
        if total_bytes < DXBC_HEADER_BYTES || total_bytes > MAX_INPUT || total_bytes % 4 != 0 {
            return 0;
        }
        let bytes = unsafe { core::slice::from_raw_parts(code.cast::<u8>(), total_bytes) };
        let Some(info) = parse_dxil_container(bytes) else {
            return 0;
        };
        if info.major != SHADER_MODEL_6_MAJOR || info.minor > SHADER_MODEL_6_MAX_MINOR {
            return 0;
        }
        (info.stage, (total_bytes / 4) as u32)
    } else {
        let stage = stage_from_program_kind(word0 >> 16);
        if stage == STAGE_INVALID {
            return 0;
        }
        let count = unsafe { code.add(1).read() };
        (stage, count)
    };
    if !out_stage.is_null() {
        unsafe { out_stage.write(stage) };
    }
    if !out_count.is_null() {
        unsafe { out_count.write(count) };
    }
    1
}

#[cfg(test)]
mod dxil_container_tests {
    use super::*;

    fn build_dxil_container(
        chunk_fourcc: u32,
        shader_kind: u32,
        major: u32,
        minor: u32,
        bitcode_magic: u32,
    ) -> std::vec::Vec<u8> {
        let mut payload = std::vec::Vec::new();
        let program_version = (shader_kind << 16) | ((major & 0xf) << 4) | (minor & 0xf);
        let bitcode: [u32; 2] = [bitcode_magic, 0x0000_0000];
        let size_in_u32 = (DXIL_PROGRAM_HEADER_BYTES / 4 + bitcode.len()) as u32;
        payload.extend_from_slice(&program_version.to_le_bytes());
        payload.extend_from_slice(&size_in_u32.to_le_bytes());
        payload.extend_from_slice(&DXIL_FOURCC.to_le_bytes());
        payload.extend_from_slice(&(0x0000_0100u32 | minor).to_le_bytes()); // DXIL 1.minor
        payload.extend_from_slice(&16u32.to_le_bytes()); // bitcode_offset relative to DxilMagic
        payload.extend_from_slice(&((bitcode.len() * 4) as u32).to_le_bytes());
        for word in bitcode {
            payload.extend_from_slice(&word.to_le_bytes());
        }

        let chunk_offset = (DXBC_HEADER_BYTES + 4) as u32;
        let total_bytes = chunk_offset + 8 + payload.len() as u32;
        let mut out = std::vec::Vec::with_capacity(total_bytes as usize);
        out.extend_from_slice(&DXBC_FOURCC.to_le_bytes());
        out.extend_from_slice(&[0u8; 16]); // checksum
        out.extend_from_slice(&1u32.to_le_bytes()); // version
        out.extend_from_slice(&total_bytes.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes()); // chunk_count
        out.extend_from_slice(&chunk_offset.to_le_bytes());
        out.extend_from_slice(&chunk_fourcc.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&payload);
        out
    }

    #[test]
    fn detects_all_six_stages_and_sm6x_versions() {
        let cases = [
            (0, STAGE_PIXEL, 6, 0),
            (1, STAGE_VERTEX, 6, 0),
            (2, STAGE_GEOMETRY, 6, 1),
            (3, STAGE_HULL, 6, 1),
            (4, STAGE_DOMAIN, 6, 2),
            (5, STAGE_COMPUTE, 6, 2),
        ];
        for (kind, expected_stage, major, minor) in cases {
            let blob = build_dxil_container(DXIL_FOURCC, kind, major, minor, LLVM_BITCODE_MAGIC);
            assert!(is_dxbc_container(&blob));
            assert!(is_dxil_container(&blob));
            let info = parse_dxil_container(&blob).expect("valid DXIL container");
            assert_eq!(info.stage, expected_stage);
            assert_eq!(info.major, major);
            assert_eq!(info.minor, minor);
            assert_eq!(info.total_bytes as usize, blob.len());
            assert_eq!(info.bitcode_bytes, 8);
            assert!(supported_shader_model(info.major, info.minor, info.stage));
        }
    }

    #[test]
    fn accepts_ildb_debug_dxil_chunk_and_c_ffi_probe() {
        let blob = build_dxil_container(ILDB_FOURCC, 5, 6, 1, LLVM_BITCODE_MAGIC);
        let mut stage = STAGE_INVALID;
        let mut major = 0;
        let mut minor = 0;
        let ok = unsafe {
            ql_dx12_dxil_probe_bytes(blob.as_ptr(), blob.len(), &mut stage, &mut major, &mut minor)
        };
        assert_eq!(ok, 1);
        assert_eq!((stage, major, minor), (STAGE_COMPUTE, 6, 1));
    }

    #[test]
    fn rejects_non_dxil_dxbc_and_malformed_containers() {
        // DXBC container with SHEX instead of DXIL
        let shex = build_dxil_container(0x5845_4853, 1, 5, 1, LLVM_BITCODE_MAGIC);
        assert!(is_dxbc_container(&shex));
        assert!(!is_dxil_container(&shex));

        // Bad LLVM bitcode magic
        let bad_bc = build_dxil_container(DXIL_FOURCC, 1, 6, 0, 0x1234_5678);
        assert!(!is_dxil_container(&bad_bc));

        // Invalid shader kind (e.g., library = 6, mesh = 13)
        let lib_shader = build_dxil_container(DXIL_FOURCC, 6, 6, 0, LLVM_BITCODE_MAGIC);
        assert!(!is_dxil_container(&lib_shader));

        // Truncated container
        let valid = build_dxil_container(DXIL_FOURCC, 0, 6, 0, LLVM_BITCODE_MAGIC);
        assert!(!is_dxil_container(&valid[..valid.len() - 4]));

        // Raw SM 5.1 token stream is not DXBC/DXIL
        let raw_sm51 = [0x0001_0051u32, 2u32];
        let raw_bytes: std::vec::Vec<u8> = raw_sm51.iter().flat_map(|w| w.to_le_bytes()).collect();
        assert!(!is_dxbc_container(&raw_bytes));
        assert!(!is_dxil_container(&raw_bytes));
    }

    #[test]
    fn shader_model_and_spirv_version_admission_rules() {
        for stage in [
            STAGE_VERTEX,
            STAGE_PIXEL,
            STAGE_COMPUTE,
            STAGE_GEOMETRY,
            STAGE_HULL,
            STAGE_DOMAIN,
        ] {
            assert!(supported_shader_model(5, 0, stage));
            assert!(supported_shader_model(5, 1, stage));
            assert!(supported_shader_model(6, 0, stage));
            assert!(supported_shader_model(6, 1, stage));
            assert!(supported_shader_model(6, 2, stage));
            assert!(!supported_shader_model(6, 3, stage));
            assert!(!supported_shader_model(7, 0, stage));
        }
        assert!(supported_shader_model(4, 0, STAGE_VERTEX));
        assert!(supported_shader_model(4, 0, STAGE_PIXEL));
        assert!(supported_shader_model(4, 0, STAGE_GEOMETRY));
        assert!(!supported_shader_model(4, 0, STAGE_COMPUTE));
        assert!(!supported_shader_model(6, 0, STAGE_INVALID));

        for minor in 0..=6 {
            assert!(valid_spirv_version_vk13(0x0001_0000 | (minor << 8)));
        }
        assert!(!valid_spirv_version_vk13(0x0001_0700));
        assert!(!valid_spirv_version_vk13(0x0002_0000));
        assert!(!valid_spirv_version_vk13(0x0001_0301));
    }

    #[test]
    fn shader_code_probe_routes_dxil_and_dxbc_and_rejects_sm63() {
        // Valid DXIL SM 6.2 pixel shader
        let blob = build_dxil_container(DXIL_FOURCC, 0, 6, 2, LLVM_BITCODE_MAGIC);
        let words: std::vec::Vec<u32> = blob
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        let mut stage = STAGE_INVALID;
        let mut count = 0;
        assert_eq!(
            unsafe { ql_dx12_shader_code_probe(words.as_ptr(), &mut stage, &mut count) },
            1
        );
        assert_eq!(stage, STAGE_PIXEL);
        assert_eq!(count as usize, words.len());

        // Unsupported SM 6.3 DXIL rejected
        let sm63 = build_dxil_container(DXIL_FOURCC, 5, 6, 3, LLVM_BITCODE_MAGIC);
        let sm63_words: std::vec::Vec<u32> = sm63
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        assert_eq!(
            unsafe { ql_dx12_shader_code_probe(sm63_words.as_ptr(), &mut stage, &mut count) },
            0
        );

        // Raw SM 5.1 vertex token stream
        let raw_vs = [0x0001_0051u32, 2u32];
        assert_eq!(
            unsafe { ql_dx12_shader_code_probe(raw_vs.as_ptr(), &mut stage, &mut count) },
            1
        );
        assert_eq!((stage, count), (STAGE_VERTEX, 2));
    }

    #[test]
    fn dxil_container_routing_matches_advertised_sm6x_caps_and_semantics_v17() {
        use crate::native_caps::{
            IMPLEMENTED_SHADER_MODEL_COUNT, SHADER_MODEL_5_1, SHADER_MODEL_6_0, SHADER_MODEL_6_1,
            SHADER_MODEL_6_2, supported_shader_models,
        };
        use crate::shader_loader::valid_native_abi;
        use crate::shader_native_contract::{
            NATIVE_STAGE_MASK, NATIVE_VERSION, NativeAbi, SEMANTICS_VERSION, SIGNATURE_LIMIT,
            TOKEN_LIMIT,
        };
        use crate::shader_native_fingerprint::UPSTREAM_PATCH_SHA256;

        // Native R0 adapter advertises SM 5.1 + SM 6.0..=6.2 via D3D12DDICAPS_TYPE_0011_SHADER_MODELS.
        let advertised = supported_shader_models(1);
        assert_eq!(advertised.len() as u32, IMPLEMENTED_SHADER_MODEL_COUNT);
        assert_eq!(
            advertised,
            &[
                SHADER_MODEL_5_1,
                SHADER_MODEL_6_0,
                SHADER_MODEL_6_1,
                SHADER_MODEL_6_2,
            ]
        );

        // Every advertised SM 6.x version routes cleanly across all 6 stages via ql_dx12_shader_code_probe.
        for (model_enum, expected_minor) in [
            (SHADER_MODEL_6_0, 0u32),
            (SHADER_MODEL_6_1, 1u32),
            (SHADER_MODEL_6_2, 2u32),
        ] {
            assert!(advertised.contains(&model_enum));
            for (kind, expected_stage) in [
                (0, STAGE_PIXEL),
                (1, STAGE_VERTEX),
                (2, STAGE_GEOMETRY),
                (3, STAGE_HULL),
                (4, STAGE_DOMAIN),
                (5, STAGE_COMPUTE),
            ] {
                let blob = build_dxil_container(
                    DXIL_FOURCC,
                    kind,
                    SHADER_MODEL_6_MAJOR,
                    expected_minor,
                    LLVM_BITCODE_MAGIC,
                );
                let words: std::vec::Vec<u32> = blob
                    .chunks_exact(4)
                    .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                    .collect();
                let mut probed_stage = STAGE_INVALID;
                let mut probed_count = 0;
                assert_eq!(
                    unsafe {
                        ql_dx12_shader_code_probe(
                            words.as_ptr(),
                            &mut probed_stage,
                            &mut probed_count,
                        )
                    },
                    1
                );
                assert_eq!(probed_stage, expected_stage);
                assert_eq!(probed_count as usize, words.len());
                assert!(supported_shader_model(
                    SHADER_MODEL_6_MAJOR,
                    expected_minor,
                    probed_stage
                ));
            }
        }

        // Shader loader requires SEMANTICS_VERSION 17 (DXIL routing) and rejects stale v16 DLLs.
        assert_eq!(SEMANTICS_VERSION, 17);
        let mut nabi = NativeAbi {
            version: NATIVE_VERSION,
            bytes: core::mem::size_of::<NativeAbi>() as u32,
            stage_mask: NATIVE_STAGE_MASK,
            signature_limit: SIGNATURE_LIMIT,
            token_limit: TOKEN_LIMIT,
            input_limit: MAX_INPUT as u32,
            output_limit: MAX_OUTPUT as u32,
            semantics_version: SEMANTICS_VERSION,
            base_commit: COMPILER_COMMIT,
            integration_patch_sha256: UPSTREAM_PATCH_SHA256,
            alignment: 0,
        };
        assert!(valid_native_abi(&nabi));
        nabi.semantics_version = 16;
        assert!(!valid_native_abi(&nabi));
    }
}
