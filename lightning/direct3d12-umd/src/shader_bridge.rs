//! Module: lightning.direct3d12_umd.shader_bridge
//! Purpose: Own a narrow callable DXBC-to-SPIR-V compiler dependency ABI.
//! Created: 2026-10-24
//! Architecture: Unchanged upstream compiler owns translation; C handles its
//! layouts. Rust snapshots input, bounds admission, serializes upstream global
//! state and retains owned output behind tokens. No native D3D caps are exposed.
use std::sync::Mutex;
pub mod shader_contract;
mod shader_native;
mod shader_buffer_bounds;
mod shader_typed_buffers;
pub mod shader_native_contract;
mod shader_native_fingerprint;
mod shader_opcodes;
use shader_contract::*;
#[repr(C)]
#[derive(Default)]
struct Metadata {
    stage: u32,
    major: u32,
    minor: u32,
    restricted: u32,
}
#[repr(C)]
#[derive(Default)]
struct Raw {
    code: *const u8,
    bytes: usize,
    flags: u32,
    reserved: u32,
}
unsafe extern "C" {
    fn ql_shader_inspect(bytes: *const u8, size: usize, metadata: *mut Metadata) -> i32;
    fn ql_shader_translate(bytes: *const u8, size: usize, stage: u32, output: *mut Raw) -> i32;
    fn ql_shader_free(bytes: *const u8);
}
struct OwnedCompilerOutput {
    raw: Raw,
    buffer_strides: [u16; 64],
    srv_layouts: shader_native_contract::NativeSrvLayouts,
    sampler_modes: shader_native_contract::NativeSamplerModes,
    buffer_formats: [u16; 64],
    sampled_images: u64,
    samplers: u64,
    root_uniforms: u64,
    storage_srvs: u64,
    storage_uavs: u64,
    storage_images:u64,
    counter_bindings:u64,
    buffer_bounds: u64,
    bounds_bindings: u64,
    image_metadata_bindings:u64,
    storage_image_metadata_bindings:u64,
    counter_slots:u64,
    uav_texel_bindings: u64,
    texel_bindings:u64,
    mixed_arrays:u64,
    sampled: bool,
    stream_output:Option<(shader_native_contract::NativeStreamOutputPlan,Vec<shader_native_contract::NativeSignature>)>,
}
impl Default for OwnedCompilerOutput {
    fn default() -> Self { Self { raw: Raw::default(), buffer_strides: [0; 64], srv_layouts:shader_native_contract::NativeSrvLayouts::EMPTY, sampler_modes:shader_native_contract::NativeSamplerModes::EMPTY, buffer_formats: [0;64], sampled_images: 0, samplers: 0, root_uniforms: 0, storage_srvs: 0, storage_uavs: 0, storage_images:0, counter_bindings:0, buffer_bounds: 0, bounds_bindings: 0,image_metadata_bindings:0, storage_image_metadata_bindings:0, counter_slots:0, uav_texel_bindings: 0, texel_bindings:0, mixed_arrays:0, sampled: false,stream_output:None } }
}
impl Drop for OwnedCompilerOutput {
    fn drop(&mut self) {
        unsafe { ql_shader_free(self.raw.code) };
    }
}
struct Entry {
    token: u64,
    code: Vec<u8>,
    buffer_strides: [u16; 64],
    srv_layouts: shader_native_contract::NativeSrvLayouts,
    sampler_modes: shader_native_contract::NativeSamplerModes,
    buffer_formats: [u16; 64],
    sampled_images: u64,
    samplers: u64,
    root_uniforms: u64,
    storage_srvs: u64,
    storage_uavs: u64,
    storage_images:u64,
    counter_bindings:u64,
    buffer_bounds: u64,
}
struct State {
    next: u64,
    entries: Vec<Entry>,
}
static RESULTS: Mutex<State> = Mutex::new(State {
    next: 1,
    entries: Vec::new(),
});
static COMPILER: Mutex<()> = Mutex::new(());
/// Exact-size valid writable storage is required. No pointer is retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderGetAbi(bytes: u32, output: *mut ShaderAbi) -> i32 {
    if output.is_null() || bytes as usize != std::mem::size_of::<ShaderAbi>() {
        return INVALID;
    }
    unsafe {
        output.write(ShaderAbi {
            version: VERSION,
            bytes,
            input_limit: MAX_INPUT as u32,
            output_limit: MAX_OUTPUT as u32,
            result_limit: MAX_RESULTS as u32,
            stages: STAGES,
            native_ddi: 0,
            reserved: 0,
            compiler_commit: COMPILER_COMMIT,
            alignment: 0,
        });
    }
    0
}
fn word(code: &[u8], index: usize) -> u32 {
    u32::from_le_bytes(
        code[index * SPIRV_WORD_BYTES..(index + 1) * SPIRV_WORD_BYTES]
            .try_into()
            .unwrap(),
    )
}
fn valid_spirv(code: &[u8], stage: u32) -> bool {
    valid_spirv_constants(code, stage, false)
}
fn valid_spirv_constants(code: &[u8], stage: u32, allow_push_constants: bool) -> bool {
    valid_spirv_bindings(code, stage, allow_push_constants, false, 0, false, false)
}
fn valid_spirv_bindings(
    code: &[u8],
    stage: u32,
    allow_push_constants: bool,
    allow_physical_buffers: bool,
    uniform_binding_mask: u64,
    allow_pixel_derivatives: bool,
    allow_sampled: bool,
) -> bool {
    valid_spirv_binding_policy(code,stage,allow_push_constants,allow_physical_buffers,uniform_binding_mask,allow_pixel_derivatives,allow_sampled,0,0,0,0,0)
}
// Different image scalar/dimension types can share one finite sampled-image
// descriptor binding. They still describe the same physical descriptor array.
    fn definition(code:&[u8],op:u32,id:u32,result:usize)->Option<usize>{
        let mut at=SPIRV_HEADER_WORDS;
        while at<code.len()/4{let n=(word(code,at)>>16) as usize;if n==0 || n>code.len()/4-at{return None;}
            if word(code,at)&65535==op && result<n && word(code,at+result)==id{return Some(at);}at+=n;
        }None
    }
fn sampled_image_array_count(code:&[u8],variable:u32)->Option<u32>{
    let v=definition(code,59,variable,2)?;
    if word(code,v)>>16<4 || word(code,v+3)!=0{return None;}
    let p=definition(code,32,word(code,v+1),1)?;
    if word(code,p)>>16!=4 || word(code,p+2)!=0{return None;}
    let a=definition(code,28,word(code,p+3),1)?;
    if word(code,a)>>16!=4{return None;}
    let image=definition(code,25,word(code,a+2),1)?;
    if word(code,image)>>16!=9 || !matches!(word(code,image+7),1|2){return None;}
    let count=definition(code,43,word(code,a+3),2)?;
    if word(code,count)>>16!=4{return None;}
    let value=word(code,count+3);(value!=0 && value<=128).then_some(value)
}
fn texel_variable(code:&[u8],variable:u32,sampled:u32)->bool{
    let Some(v)=definition(code,59,variable,2)else{return false;};
    if word(code,v)>>16!=4 || word(code,v+3)!=0{return false;}
    let Some(p)=definition(code,32,word(code,v+1),1)else{return false;};
    if word(code,p)>>16!=4 || word(code,p+2)!=0{return false;}
    let mut image=word(code,p+3);
    if let Some(a)=definition(code,28,image,1){if word(code,a)>>16!=4{return false;}image=word(code,a+2);}
    definition(code,25,image,1).is_some_and(|i|word(code,i)>>16==9 && word(code,i+3)==5 && word(code,i+7)==sampled)
}
fn valid_spirv_binding_policy(
    code: &[u8],
    stage: u32,
    allow_push_constants: bool,
    allow_physical_buffers: bool,
    uniform_binding_mask: u64,
    allow_pixel_derivatives: bool,
    allow_sampled: bool,
    bounds_variable: u32,
    mixed_arrays:u64,
    counter_slots:u64,
    texel_bindings:u64,
    uav_texel_bindings:u64,
) -> bool {
    if code.len() < SPIRV_HEADER_WORDS * SPIRV_WORD_BYTES
        || code.len() % SPIRV_WORD_BYTES != 0
        || word(code, 0) != SPIRV_MAGIC
        || word(code, 1) != SPIRV_VERSION_1_0
        || word(code, 3) == 0
        || word(code, 4) != 0
    {
        return false;
    }
    let mut index = SPIRV_HEADER_WORDS;
    let mut entry = false;
    let mut layer_cap = false;
    let mut geometry_cap = false;
    let mut layer_builtin = false;
    let mut uniform_variables = [0u32; 257];
    let mut variable_count = 0usize;
    let mut descriptor_bindings = [(0u32, 0u32); 257];
    let mut binding_count = 0usize;
    let mut descriptor_sets = [0u32; 257];
    let mut set_count = 0usize;

    while index < code.len() / SPIRV_WORD_BYTES {
        let instruction = word(code, index);
        let count = (instruction >> SPIRV_WORD_COUNT_SHIFT) as usize;
        let operation = instruction & SPIRV_OPCODE_MASK;

        if count == 0 || count > code.len() / SPIRV_WORD_BYTES - index {
            return false;
        }
        if operation == 14 {
            if count != 3
                || (word(code, index + 1) != 0
                    && !(allow_physical_buffers
                        && word(code, index + 1) == SPIRV_ADDRESS_PHYSICAL_STORAGE_BUFFER))
                || word(code, index + 2) != 1
            {
                return false;
            }
        }
        if operation == SPIRV_OP_EXTENSION {
            let extension =
                &code[(index + 1) * SPIRV_WORD_BYTES..(index + count) * SPIRV_WORD_BYTES];
            if !((allow_sampled || texel_bindings!=0 || uav_texel_bindings!=0) && extension == b"SPV_EXT_descriptor_indexing\0")
                && !(allow_physical_buffers && extension == SPIRV_PHYSICAL_STORAGE_BUFFER_EXTENSION)
                && (stage != STAGE_VERTEX
                    || (extension != SPIRV_DRAW_PARAMETERS_EXTENSION
                        && extension != SPIRV_VERTEX_LAYER_EXTENSION))
            {
                return false;
            }
        }
        if operation == SPIRV_OP_CAPABILITY {
            if count != 2 {
                return false;
            }
            let capability = word(code, index + 1);
            if capability == SPIRV_CAPABILITY_VERTEX_LAYER && stage == STAGE_VERTEX {
                layer_cap = true;
            } else if capability == SPIRV_CAPABILITY_GEOMETRY && stage == STAGE_VERTEX {
                geometry_cap = true;
            } else if capability == SPIRV_CAPABILITY_GEOMETRY && stage == STAGE_GEOMETRY {
                // The native geometry entry uses genuine geometry execution.
            } else if capability==SPIRV_CAPABILITY_GEOMETRY && stage==STAGE_PIXEL && allow_physical_buffers {
                // Native PrimitiveID is generated by the rasterizer. Module
                // creation separately requires the selected Geometry feature.
            } else if capability==57 && allow_physical_buffers && matches!(stage,STAGE_GEOMETRY|STAGE_PIXEL) {
                // Selected devices enable multiViewport for genuine viewport-array IO.
            } else if matches!(capability,32|33) && allow_physical_buffers && matches!(stage,STAGE_VERTEX|STAGE_PIXEL|STAGE_GEOMETRY|STAGE_HULL|STAGE_DOMAIN) {
                // Native clip/cull arrays are bounded to eight combined lanes;
                // module creation checks the selected and enabled features.
            } else if matches!(capability,35|52) && stage==STAGE_PIXEL && allow_physical_buffers {
                // Native SampleIndex and explicit interpolation require selected sample-rate support at module creation.
            } else if matches!(capability,53|54) && stage==STAGE_GEOMETRY {
                // TransformFeedback is emitted by the separate native SO plan entry.
            } else if capability==3 && matches!(stage,STAGE_HULL|STAGE_DOMAIN) {
                // Native tessellation control/evaluation modules.
            } else if matches!(
                capability,
                SPIRV_CAPABILITY_PHYSICAL_STORAGE_BUFFER
                    | SPIRV_CAPABILITY_SAMPLED_BUFFER
                    | SPIRV_CAPABILITY_IMAGE_BUFFER
            ) && allow_physical_buffers
            {
                // Physical addressing and the upstream raw-SRV declaration capability
                // are admitted only by the separately proved binding protocol.
                // Ordinary descriptor-backed variables remain forbidden below.
            } else if capability==25 && allow_sampled {
                // Gather offsets are normalized to signed six-bit D3D values;
                // native module creation checks the selected gather feature/range.
            } else if matches!(capability,5304|5311) && texel_bindings!=0 {
                // Real typed SRVs use the selected uniform-texel indexing features.
            } else if matches!(capability,5305|5312|55|56|5301) && uav_texel_bindings!=0 {
                // Genuine typed UAV views use selected storage-texel indexing
                // and formatless read/write features; atomics retain R32 types.
            } else if matches!(capability,28|29|30|31|43|44|45|48|49|55|56|5301|5306|5307|5308|5309) && allow_sampled {
                // Fixed arrays use observed dynamic/nonuniform sampled-image indexing. Runtime arrays remain forbidden.
            } else if capability == SPIRV_CAPABILITY_IMAGE_QUERY && (allow_sampled || texel_bindings!=0 || uav_texel_bindings!=0) {
                // Only the proved native image-binding protocol can query descriptors.
            } else if capability == SPIRV_CAPABILITY_DERIVATIVE_CONTROL
                && allow_pixel_derivatives
                && stage == STAGE_PIXEL
            {
                // Vulkan1.0 core; never enabled by the original shared/container
                // or any earlier native compiler publication policy.
            } else if capability != SPIRV_CAPABILITY_SHADER
                && !(stage == STAGE_VERTEX && capability == SPIRV_CAPABILITY_DRAW_PARAMETERS)
            {
                return false;
            }
        }
        if operation == SPIRV_OP_DECORATE
            && count == 4
            && word(code, index + 2) == SPIRV_DECORATION_BUILTIN
            && word(code, index + 3) == SPIRV_BUILTIN_LAYER
        {
            layer_builtin = true;
        }
        if operation == SPIRV_OP_ENTRY_POINT {
            if count < 4
                || word(code, index + 1)
                    != [
                        SPIRV_EXECUTION_VERTEX,
                        SPIRV_EXECUTION_PIXEL,
                        SPIRV_EXECUTION_COMPUTE,
                        SPIRV_EXECUTION_GEOMETRY,
                        SPIRV_EXECUTION_HULL,
                        SPIRV_EXECUTION_DOMAIN,
                    ].get(stage as usize).copied().unwrap_or(u32::MAX)
            {
                return false;
            }
            entry = true;
        }
        if operation == SPIRV_OP_DECORATE
            && count >= 3
            && matches!(
                word(code, index + 2),
                SPIRV_DECORATION_BINDING | SPIRV_DECORATION_DESCRIPTOR_SET
            )
        {
            if uniform_binding_mask == 0 || count != 4 {
                return false;
            }
            let id = word(code, index + 1);
            let value = word(code, index + 3);
            if id == 0 || id >= word(code, 3) {
                return false;
            }
            if word(code, index + 2) == SPIRV_DECORATION_BINDING {
                if value >= 256
                    || (value>=192 && texel_bindings&(1u64<<(value-192))==0)
                    || (value>=128 && value<192 && counter_slots&(1u64<<(value-128))==0)
                    || (value>=64 && value<128 && (mixed_arrays|uav_texel_bindings)&(1u64<<(value-64))==0)
                    || (id != bounds_variable && uniform_binding_mask & (1u64 << (value%64)) == 0)
                    || (id == bounds_variable && value != 0)
                    || binding_count == 257
                    || descriptor_bindings[..binding_count]
                        .iter()
                        .any(|&(v, b)| v == id || (b == value && v != bounds_variable && id != bounds_variable
                            && !((allow_sampled || uav_texel_bindings!=0) && sampled_image_array_count(code,v).is_some_and(|count|sampled_image_array_count(code,id)==Some(count)))))
                {
                    return false;
                }
                descriptor_bindings[binding_count] = (id, value);
                binding_count += 1;
            } else {
                if value != u32::from(id == bounds_variable) || set_count == 257 || descriptor_sets[..set_count].contains(&id) {
                    return false;
                }
                descriptor_sets[set_count] = id;
                set_count += 1;
            }
        }
        if operation == SPIRV_OP_VARIABLE
            && count >= 4
            && (word(code, index + 3) == SPIRV_STORAGE_UNIFORM
                || (word(code, index + 3) == SPIRV_STORAGE_UNIFORM_CONSTANT && (allow_sampled ||
                    (texel_bindings!=0 && texel_variable(code,word(code,index+2),1) && descriptor_bindings[..binding_count].iter().any(|&(id,b)|id==word(code,index+2) && (192..256).contains(&b) && texel_bindings&(1u64<<(b-192))!=0)) ||
                    (uav_texel_bindings!=0 && texel_variable(code,word(code,index+2),2) && descriptor_bindings[..binding_count].iter().any(|&(id,b)|id==word(code,index+2) && (64..128).contains(&b) && uav_texel_bindings&(1u64<<(b-64))!=0)))))
            && uniform_binding_mask != 0
        {
            let id = word(code, index + 2);
            if id == 0
                || id >= word(code, 3)
                || variable_count == 257
                || uniform_variables[..variable_count].contains(&id)
            {
                return false;
            }
            uniform_variables[variable_count] = id;
            variable_count += 1;
        } else if operation == SPIRV_OP_VARIABLE
            && count >= 4
            && !(allow_push_constants && word(code, index + 3) == SPIRV_STORAGE_PUSH_CONSTANT)
            && matches!(
                word(code, index + 3),
                SPIRV_STORAGE_UNIFORM_CONSTANT
                    | SPIRV_STORAGE_UNIFORM
                    | SPIRV_STORAGE_PUSH_CONSTANT
                    | SPIRV_STORAGE_STORAGE_BUFFER
            )
        {
            return false;
        }
        index += count;
    }
    if variable_count != binding_count
        || variable_count != set_count
        || uniform_variables[..variable_count].iter().any(|id| {
            !descriptor_sets[..set_count].contains(id)
                || !descriptor_bindings[..binding_count]
                    .iter()
                    .any(|&(v, _)| v == *id)
        })
    {
        return false;
    }
    entry && (!geometry_cap || layer_cap) && (stage==STAGE_GEOMETRY || layer_cap == layer_builtin)
}
/// Input/output must be valid disjoint storage throughout this call. Compilation
/// borrows only our owned snapshot, and success publishes only an owned token.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderCompile(
    input: *const u8,
    size: usize,
    stage: u32,
    bytes: u32,
    output: *mut ShaderResult,
) -> i32 {
    if input.is_null()
        || output.is_null()
        || size < MIN_INPUT
        || size > MAX_INPUT
        || stage > STAGE_COMPUTE
        || bytes as usize != std::mem::size_of::<ShaderResult>()
    {
        return INVALID;
    }
    let mut snapshot = Vec::new();

    if snapshot.try_reserve_exact(size).is_err() {
        return NO_MEMORY;
    }
    snapshot.extend_from_slice(unsafe { std::slice::from_raw_parts(input, size) });
    let Ok(_compiler) = COMPILER.lock() else {
        return FAIL;
    };
    let mut metadata = Metadata::default();
    let status = unsafe { ql_shader_inspect(snapshot.as_ptr(), size, &mut metadata) };

    if status < 0 {
        return FAIL;
    }
    if metadata.stage != stage
        || metadata.major != SHADER_MODEL_MAJOR
        || !(SHADER_MODEL_MINOR..=SHADER_MODEL_MAX_MINOR).contains(&metadata.minor)
        || metadata.restricted != 0
    {
        return UNSUPPORTED;
    }
    let mut compiled = OwnedCompilerOutput::default();
    let status = unsafe { ql_shader_translate(snapshot.as_ptr(), size, stage, &mut compiled.raw) };

    if status < 0 {
        return FAIL;
    }
    unsafe { publish_compiled(compiled, stage, bytes, output) }
}

/// Both compiler entry points share ownership, SPIR-V validation and quotas.
unsafe fn publish_compiled(
    compiled: OwnedCompilerOutput,
    stage: u32,
    bytes: u32,
    output: *mut ShaderResult,
) -> i32 {
    unsafe { publish_compiled_constants(compiled, stage, bytes, output, false) }
}
unsafe fn publish_compiled_constants(
    compiled: OwnedCompilerOutput,
    stage: u32,
    bytes: u32,
    output: *mut ShaderResult,
    allow_push_constants: bool,
) -> i32 {
    unsafe {
        publish_compiled_resource_policy(
            compiled,
            stage,
            bytes,
            output,
            allow_push_constants,
            false,
            0,
            false,
        )
    }
}
unsafe fn publish_compiled_bindings(
    compiled: OwnedCompilerOutput,
    stage: u32,
    bytes: u32,
    output: *mut ShaderResult,
) -> i32 {
    unsafe {
        publish_compiled_resource_policy(compiled, stage, bytes, output, true, true, 0, false)
    }
}
unsafe fn publish_compiled_tables(
    compiled: OwnedCompilerOutput,
    stage: u32,
    bytes: u32,
    output: *mut ShaderResult,
    mask: u64,
) -> i32 {
    unsafe {
        publish_compiled_resource_policy(compiled, stage, bytes, output, true, true, mask, false)
    }
}
unsafe fn publish_compiled_pixel_derivatives(
    compiled: OwnedCompilerOutput,
    stage: u32,
    bytes: u32,
    output: *mut ShaderResult,
    mask: u64,
) -> i32 {
    if stage != STAGE_PIXEL {
        return UNSUPPORTED;
    }
    unsafe {
        publish_compiled_resource_policy(compiled, stage, bytes, output, true, true, mask, true)
    }
}
unsafe fn publish_compiled_pixel_coverage(
    compiled: OwnedCompilerOutput,
    stage: u32,
    bytes: u32,
    output: *mut ShaderResult,
    mask: u64,
) -> i32 {
    if stage != STAGE_PIXEL {
        return UNSUPPORTED;
    }
    unsafe {
        publish_compiled_resource_coverage(
            compiled, stage, bytes, output, true, true, mask, true, true,
        )
    }
}
unsafe fn publish_compiled_resource_policy(
    compiled: OwnedCompilerOutput,
    stage: u32,
    bytes: u32,
    output: *mut ShaderResult,
    allow_push_constants: bool,
    allow_physical_buffers: bool,
    uniform_binding_mask: u64,
    allow_pixel_derivatives: bool,
) -> i32 {
    unsafe {
        publish_compiled_resource_coverage(
            compiled,
            stage,
            bytes,
            output,
            allow_push_constants,
            allow_physical_buffers,
            uniform_binding_mask,
            allow_pixel_derivatives,
            false,
        )
    }
}
// General shaders use the existing optional raster entry transforms. Their
// arithmetic stays upstream. Resource lowering and bounds precede transforms.
// D3D clamps depth with numeric min/max: a NaN reaches Viewport.MinDepth.
// Replacing NaN with zero before Vulkan's viewport clamp gives that result for
// the admitted [0,1] viewport range, without a new dynamic binding or root word.
// D3D coverage is zero for helper invocations. Vulkan permits nonzero helper
// masks, so guard each genuine SampleMask input load before resource lowering.
// Consumed coverage needs the native extension to preserve clipped polygons.
// Backend admission requires that extension for these marked modules.
fn normalize_native_input_coverage(code:&mut Vec<u8>)->Result<(),i32> {
    let mut words=Vec::new();words.try_reserve_exact(code.len()/4).map_err(|_|NO_MEMORY)?;
    words.extend(code.chunks_exact(4).map(|b|u32::from_le_bytes(b.try_into().unwrap())));
    let mut instructions=Vec::new();let mut at=5;
    while at<words.len(){let n=(words[at]>>16)as usize;if n==0 || n>words.len()-at{return Err(UNSUPPORTED);}
        instructions.try_reserve(1).map_err(|_|NO_MEMORY)?;instructions.push(at);at+=n;}
    let definition=|id:u32,op:u32,result:usize|->Option<&[u32]>{instructions.iter().find_map(|&at|{let n=(words[at]>>16)as usize;(words[at]&65535==op && n>result && words[at+result]==id).then(||&words[at..at+n])})};
    let input=|id|definition(id,59,2).is_some_and(|v|v.len()>=4 && v[3]==1);
    let mut mask=0;let mut helper=0;let mut boolean=0;
    for &at in &instructions{let n=(words[at]>>16)as usize;let op=words[at]&65535;
        if op==20 && n==2{boolean=words[at+1];}
        if op==71 && n>=3 && input(words[at+1]){
            if n==4 && words[at+2]==11{match words[at+3]{20=>mask=words[at+1],23=>helper=words[at+1],_=>{}}}
        }
    }
    if mask==0{return Ok(());}
    // A marked backend retains the source primitive mask across clip expansion.
    let mut pointers=Vec::new();let mut loads=0u32;let mut scalar=0;let mut zero=0;
    for &at in &instructions{let n=(words[at]>>16)as usize;let op=words[at]&65535;
        if matches!(op,65|66) && n>=5 && words[at+3]==mask{
            pointers.try_reserve(1).map_err(|_|NO_MEMORY)?;pointers.push(words[at+2]);
        }
        if op==61 && n>=4 && pointers.contains(&words[at+3]){
            let ty=words[at+1];if scalar!=0 && scalar!=ty{return Err(UNSUPPORTED);}scalar=ty;loads+=1;
        }
    }
    if loads==0{return Ok(());}
    definition(scalar,21,1).filter(|v|v.len()==4 && v[2]==32).ok_or(UNSUPPORTED)?;
    for &at in &instructions{if words[at]&65535==43 && words[at]>>16==4 && words[at+1]==scalar && words[at+3]==0{zero=words[at+2];}}
    let first_type=instructions.iter().copied().find(|&at|(19..=39).contains(&(words[at]&65535))).ok_or(UNSUPPORTED)?;
    let function=instructions.iter().copied().find(|&at|words[at]&65535==54).ok_or(UNSUPPORTED)?;
    let mut next=words[3];let new_boolean=boolean==0;let new_zero=zero==0;let new_helper=helper==0;
    if new_boolean{boolean=next;next=next.checked_add(1).ok_or(UNSUPPORTED)?;}
    if new_zero{zero=next;next=next.checked_add(1).ok_or(UNSUPPORTED)?;}
    let pointer=next;if new_helper{helper=next.checked_add(1).ok_or(UNSUPPORTED)?;next=next.checked_add(2).ok_or(UNSUPPORTED)?;}
    let bound=next.checked_add(loads.checked_mul(2).ok_or(UNSUPPORTED)?).filter(|n|*n<=0x3fffff).ok_or(UNSUPPORTED)?;
    let mut out=Vec::new();out.try_reserve_exact(words.len()+loads as usize*10+40).map_err(|_|NO_MEMORY)?;
    out.extend_from_slice(&words[..5]);out[3]=bound;
    let marker_at=instructions.iter().copied().find(|&at|matches!(words[at]&65535,71..=75|19..=39)).ok_or(UNSUPPORTED)?;
    for &at in &instructions{let n=(words[at]>>16)as usize;let op=words[at]&65535;
        if at==marker_at {
            let text=b"QemuLightning.NativeInputCoverage.1\0";let count=text.len().div_ceil(4);
            out.push(((count as u32+1)<<16)|330);
            for bytes in text.chunks(4){let mut word=[0u8;4];word[..bytes.len()].copy_from_slice(bytes);out.push(u32::from_le_bytes(word));}
            out[1]=out[1].max(0x0001_0100);
        }
        if at==first_type && new_helper{out.extend_from_slice(&[0x40047,helper,11,23]);}
        if at==function{
            if new_boolean{out.extend_from_slice(&[0x20014,boolean]);}
            if new_zero{out.extend_from_slice(&[0x4002b,scalar,zero,0]);}
            if new_helper{out.extend_from_slice(&[0x40020,pointer,1,boolean,0x4003b,pointer,helper,1]);}
        }
        let start=out.len();out.extend_from_slice(&words[at..at+n]);
        if op==15 && new_helper{out[start]=((n as u32+1)<<16)|15;out.push(helper);}
        if op==61 && n>=4 && pointers.contains(&words[at+3]){
            let raw=next;let is_helper=next+1;next+=2;out[start+2]=raw;
            out.extend_from_slice(&[0x4003d,boolean,is_helper,helper,0x600a9,scalar,words[at+2],is_helper,zero,raw]);
        }
    }
    if out.len()>MAX_OUTPUT/4{return Err(UNSUPPORTED);}
    debug_assert_eq!(next,bound);
    code.try_reserve_exact(out.len()*4-code.len()).map_err(|_|NO_MEMORY)?;code.clear();for word in out{code.extend_from_slice(&word.to_le_bytes());}Ok(())
}
fn normalize_native_depth_nan(code:&mut Vec<u8>)->Result<(),i32> {
    let mut words=Vec::new();words.try_reserve_exact(code.len()/4).map_err(|_|NO_MEMORY)?;
    words.extend(code.chunks_exact(4).map(|b|u32::from_le_bytes(b.try_into().unwrap())));
    let mut depth=0;let mut boolean=0;let mut function=0;let mut at=5;
    while at<words.len(){let n=(words[at]>>16)as usize;let op=words[at]&65535;if n==0 || n>words.len()-at{return Err(UNSUPPORTED);}
        if op==71 && n==4 && words[at+2]==11 && words[at+3]==22 {if depth!=0{return Err(UNSUPPORTED);}depth=words[at+1];}
        if op==20 && n==2 {boolean=words[at+1];}
        if op==54 && function==0 {function=at;}
        at+=n;
    }
    if depth==0{return Ok(());}
    let definition=|id:u32,opcode:u32,result:usize|->Option<&[u32]>{let mut at=5;while at<words.len(){let n=(words[at]>>16)as usize;if words[at]&65535==opcode && n>result && words[at+result]==id{return Some(&words[at..at+n]);}at+=n;}None};
    let variable=definition(depth,59,2).filter(|v|v.len()>=4 && v[3]==3).ok_or(UNSUPPORTED)?;
    let pointer=definition(variable[1],32,1).filter(|v|v.len()==4 && v[2]==3).ok_or(UNSUPPORTED)?;let scalar=pointer[3];
    definition(scalar,22,1).filter(|v|v.len()==3 && v[2]==32).ok_or(UNSUPPORTED)?;
    let mut stores=0u32;let mut zero=0;at=5;
    while at<words.len(){let n=(words[at]>>16)as usize;let op=words[at]&65535;
        if op==62 && n>=3 && words[at+1]==depth{stores+=1;}
        if op==43 && n==4 && words[at+1]==scalar && words[at+3]==0 {zero=words[at+2];}
        at+=n;
    }
    if stores==0{return Ok(());}
    if function==0{return Err(UNSUPPORTED);}
    let mut next=words[3];let new_boolean=boolean==0;let new_zero=zero==0;
    if new_boolean{boolean=next;next=next.checked_add(1).ok_or(UNSUPPORTED)?;}
    if new_zero{zero=next;next=next.checked_add(1).ok_or(UNSUPPORTED)?;}
    let bound=next.checked_add(stores.checked_mul(2).ok_or(UNSUPPORTED)?).filter(|n|*n<=0x3fffff).ok_or(UNSUPPORTED)?;
    let length=words.len().checked_add(stores as usize*10+usize::from(new_boolean)*2+usize::from(new_zero)*4).filter(|n|*n<=MAX_OUTPUT/4).ok_or(UNSUPPORTED)?;
    let mut out=Vec::new();out.try_reserve_exact(length).map_err(|_|NO_MEMORY)?;out.extend_from_slice(&words[..5]);out[3]=bound;at=5;
    while at<words.len(){let n=(words[at]>>16)as usize;let op=words[at]&65535;
        if at==function{if new_boolean{out.extend_from_slice(&[0x20014,boolean]);}if new_zero{out.extend_from_slice(&[0x4002b,scalar,zero,0]);}}
        if op==62 && n>=3 && words[at+1]==depth {
            let nan=next;let fixed=next+1;next+=2;let value=words[at+2];
            out.extend_from_slice(&[0x4009c,boolean,nan,value,0x600a9,scalar,fixed,nan,zero,value]);
            let start=out.len();out.extend_from_slice(&words[at..at+n]);out[start+2]=fixed;
        }else{out.extend_from_slice(&words[at..at+n]);}
        at+=n;
    }
    debug_assert_eq!(next,bound);debug_assert_eq!(out.len(),length);
    code.try_reserve_exact(out.len()*4-code.len()).map_err(|_|NO_MEMORY)?;code.clear();for word in out{code.extend_from_slice(&word.to_le_bytes());}Ok(())
}

unsafe fn publish_compiled_general_resources(
    compiled: OwnedCompilerOutput, stage: u32, bytes: u32,
    output: *mut ShaderResult, mask: u64,
) -> i32 {
    if compiled.raw.code.is_null() || compiled.raw.bytes > MAX_OUTPUT || compiled.raw.bytes % 4 != 0 {
        return UNSUPPORTED;
    }
    let data = unsafe { std::slice::from_raw_parts(compiled.raw.code, compiled.raw.bytes) };
    let mut words = Vec::new();
    if words.try_reserve_exact(data.len() / 4).is_err() { return NO_MEMORY; }
    words.extend(data.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())));
    let point = stage == STAGE_VERTEX && point_size_shape(&words, false).is_some();
    let coverage = stage == STAGE_PIXEL && alpha_coverage_shape(&words, false).is_some();
    unsafe {
        publish_compiled_resource_transformed(
            compiled, stage, bytes, output, true, true, mask, stage == STAGE_PIXEL, coverage, point,
        )
    }
}
// Point transformation is optional after the strict new vertex proof succeeds.
// An ordinary module stays usable when its entry shape cannot add PointSize;
// no failure in instruction/lane/resource validation can fall back to old proof.
unsafe fn publish_compiled_vertex_operations(
    compiled: OwnedCompilerOutput,
    stage: u32,
    bytes: u32,
    output: *mut ShaderResult,
    mask: u64,
) -> i32 {
    if stage != STAGE_VERTEX
        || compiled.raw.code.is_null()
        || compiled.raw.bytes > MAX_OUTPUT
        || compiled.raw.bytes % 4 != 0
    {
        return UNSUPPORTED;
    }
    let data = unsafe { std::slice::from_raw_parts(compiled.raw.code, compiled.raw.bytes) };
    let mut words = Vec::new();
    if words.try_reserve_exact(data.len() / 4).is_err() {
        return NO_MEMORY;
    }
    words.extend(
        data.chunks_exact(4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap())),
    );
    let point = point_size_shape(&words, false).is_some()
        && words[3].checked_add(9).is_some_and(|b| b <= 0x3fffff);
    unsafe {
        publish_compiled_resource_transformed(
            compiled, stage, bytes, output, true, true, mask, false, false, point,
        )
    }
}
unsafe fn publish_compiled_vertex_point_size(
    compiled: OwnedCompilerOutput,
    stage: u32,
    bytes: u32,
    output: *mut ShaderResult,
    mask: u64,
) -> i32 {
    if stage != STAGE_VERTEX {
        return UNSUPPORTED;
    }
    unsafe {
        publish_compiled_resource_transformed(
            compiled, stage, bytes, output, true, true, mask, false, false, true,
        )
    }
}
unsafe fn publish_compiled_resource_coverage(
    compiled: OwnedCompilerOutput,
    stage: u32,
    bytes: u32,
    output: *mut ShaderResult,
    allow_push_constants: bool,
    allow_physical_buffers: bool,
    uniform_binding_mask: u64,
    allow_pixel_derivatives: bool,
    pixel_coverage: bool,
) -> i32 {
    unsafe {
        publish_compiled_resource_transformed(
            compiled,
            stage,
            bytes,
            output,
            allow_push_constants,
            allow_physical_buffers,
            uniform_binding_mask,
            allow_pixel_derivatives,
            pixel_coverage,
            false,
        )
    }
}
unsafe fn publish_compiled_resource_transformed(
    compiled: OwnedCompilerOutput,
    stage: u32,
    bytes: u32,
    output: *mut ShaderResult,
    allow_push_constants: bool,
    allow_physical_buffers: bool,
    uniform_binding_mask: u64,
    allow_pixel_derivatives: bool,
    pixel_coverage: bool,
    vertex_point_size: bool,
) -> i32 {
    if compiled.raw.code.is_null()
        || compiled.raw.bytes > MAX_OUTPUT
        || compiled.raw.flags & COMPILER_FLAG_REPLACED != 0
    {
        return FAIL;
    }
    let data = unsafe { std::slice::from_raw_parts(compiled.raw.code, compiled.raw.bytes) };
    let capture;
    let data=if let Some((plan,signatures))=compiled.stream_output.as_ref(){
        capture=match shader_native::lower_stream_output(data,plan,signatures){Some(v)=>v,None=>return UNSUPPORTED};capture.as_slice()
    }else{data};
    let texels;
    let data=if compiled.texel_bindings|compiled.uav_texel_bindings|compiled.storage_image_metadata_bindings!=0{texels=match shader_typed_buffers::descriptor_indexing_extension(data){Some(v)=>v,None=>return UNSUPPORTED};texels.as_slice()}else{data};


    if !(if allow_physical_buffers {
        valid_spirv_binding_policy(data,stage,true,true,uniform_binding_mask,allow_pixel_derivatives,compiled.sampled,0,compiled.mixed_arrays,compiled.counter_slots,compiled.texel_bindings,compiled.uav_texel_bindings)
    } else if allow_push_constants {
        valid_spirv_constants(data, stage, true)
    } else {
        valid_spirv(data, stage)
    }) {
        return UNSUPPORTED;
    }
    let mut owned = Vec::new();

    if owned.try_reserve_exact(data.len()).is_err() {
        return NO_MEMORY;
    }
    owned.extend_from_slice(data);
    if allow_physical_buffers && stage==STAGE_PIXEL {
        if let Err(status)=normalize_native_depth_nan(&mut owned){return status;}
        if let Err(status)=normalize_native_input_coverage(&mut owned){return status;}
    }
    if compiled.bounds_bindings != 0 {
        let Some((bounded,variable)) = shader_buffer_bounds::instrument(&owned,compiled.bounds_bindings,compiled.mixed_arrays,compiled.image_metadata_bindings,compiled.storage_image_metadata_bindings) else {  return UNSUPPORTED; };
        if !valid_spirv_binding_policy(&bounded,stage,true,true,uniform_binding_mask,allow_pixel_derivatives,compiled.sampled,variable,compiled.mixed_arrays,compiled.counter_slots,compiled.texel_bindings,compiled.uav_texel_bindings) {  return UNSUPPORTED; }
        owned = bounded;
    }
    if pixel_coverage {
        let mut words = Vec::new();
        if words.try_reserve_exact(owned.len() / 4 + 40).is_err() {
            return NO_MEMORY;
        }
        words.extend(
            owned.chunks_exact(4)
                .map(|b| u32::from_le_bytes(b.try_into().unwrap())),
        );
        let Some(shape) = alpha_coverage_shape(&words, false) else {
            return UNSUPPORTED;
        };
        let base = words[3];
        let Some(bound) = base.checked_add(8).filter(|b| *b <= 0x3fffff) else {
            return UNSUPPORTED;
        };
        let boolean = if shape.boolean != 0 {
            shape.boolean
        } else {
            base
        };
        let mut transformed = Vec::new();
        if transformed.try_reserve_exact(words.len() + 40).is_err() {
            return NO_MEMORY;
        }
        for (at, &word) in words.iter().enumerate() {
            if at == shape.annotation_word {
                transformed.extend_from_slice(&[0x40047, base + 1, 1, ALPHA_COVERAGE_SPEC_ID]);
            }
            if at == shape.function_word {
                if shape.boolean == 0 {
                    transformed.extend_from_slice(&[0x20014, boolean]);
                }
                transformed.extend_from_slice(&[0x30031, boolean, base + 1]);
            }
            if at == shape.return_word {
                transformed.extend_from_slice(&alpha_coverage_epilogue(shape, base, boolean));
            }
            transformed.push(word);
        }
        transformed[3] = bound;
        if !alpha_coverage_guarded(&transformed) {
            return UNSUPPORTED;
        }
        if transformed.len() > MAX_OUTPUT / 4 {
            return UNSUPPORTED;
        }
        if owned
            .try_reserve_exact(transformed.len() * 4 - owned.len())
            .is_err()
        {
            return NO_MEMORY;
        }
        owned.clear();
        for word in transformed {
            owned.extend_from_slice(&word.to_le_bytes());
        }
    }
    if vertex_point_size {
        let mut words = Vec::new();
        if words.try_reserve_exact(owned.len() / 4).is_err() {
            return NO_MEMORY;
        }
        words.extend(
            owned.chunks_exact(4)
                .map(|b| u32::from_le_bytes(b.try_into().unwrap())),
        );
        let Some(shape) = point_size_shape(&words, false) else {
            return UNSUPPORTED;
        };
        let base = words[3];
        let Some(bound) = base.checked_add(9).filter(|b| *b <= 0x3fffff) else {
            return UNSUPPORTED;
        };
        let pointer = if shape.pointer != 0 {
            shape.pointer
        } else {
            base
        };
        let mut transformed = Vec::new();
        if transformed
            .try_reserve_exact(words.len() + shape.entry_words + 48)
            .is_err()
        {
            return NO_MEMORY;
        }
        for (at, &word) in words.iter().enumerate() {
            if at == shape.entry_word + shape.entry_words {
                transformed.extend_from_slice(&[
                    ((shape.entry_words as u32 + 2) << 16) | 15,
                    0,
                    base + 6,
                ]);
                transformed.extend_from_slice(&POINT_ENTRY_WORDS);
                transformed.extend_from_slice(
                    &words[shape.entry_word + 5..shape.entry_word + shape.entry_words],
                );
                transformed.push(base + 2);
            }
            if at == shape.annotation_word {
                transformed.extend_from_slice(&[0x40047, base + 2, 11, 1]);
            }
            if at == shape.function_word {
                if shape.pointer == 0 {
                    transformed.extend_from_slice(&[0x40020, pointer, 3, shape.float]);
                }
                transformed.extend_from_slice(&[
                    0x4002b,
                    shape.float,
                    base + 1,
                    0x3f800000,
                    0x4003b,
                    pointer,
                    base + 2,
                    3,
                ]);
            }
            transformed.push(if at == shape.entry_word + 2 {
                base + 3
            } else {
                word
            });
        }
        transformed.extend_from_slice(&point_size_wrappers(
            shape.entry,
            shape.void_type,
            shape.function_type,
            base,
        ));
        transformed[3] = bound;
        if transformed.len() > MAX_OUTPUT / 4 || !point_size_one(&transformed) {
            return UNSUPPORTED;
        }
        if owned
            .try_reserve_exact(transformed.len() * 4 - owned.len())
            .is_err()
        {
            return NO_MEMORY;
        }
        owned.clear();
        for word in transformed {
            owned.extend_from_slice(&word.to_le_bytes());
        }
    }
    let Ok(mut state) = RESULTS.lock() else {
        return FAIL;
    };

    if state.entries.len() >= MAX_RESULTS
        || state
            .entries
            .iter()
            .map(|entry| entry.code.len())
            .sum::<usize>()
            + owned.len()
            > OUTPUT_QUOTA
        || state.next == u64::MAX
    {
        return NO_MEMORY;
    }
    if state.entries.try_reserve(1).is_err() {
        return NO_MEMORY;
    }
    let token = state.next;
    state.next += 1;
    let code_bytes = owned.len() as u64;
    state.entries.push(Entry { token, code: owned, buffer_strides: compiled.buffer_strides,srv_layouts:compiled.srv_layouts,sampler_modes:compiled.sampler_modes, buffer_formats: compiled.buffer_formats, sampled_images: compiled.sampled_images, samplers: compiled.samplers, root_uniforms: compiled.root_uniforms, storage_srvs: compiled.storage_srvs, storage_uavs: compiled.storage_uavs, storage_images:compiled.storage_images, counter_bindings:compiled.counter_bindings, buffer_bounds: compiled.buffer_bounds });
    unsafe {
        output.write(ShaderResult {
            version: VERSION,
            bytes,
            token,
            code_bytes,
            stage,
            reserved: 0,
        });
    }
    0
}
/// Copy-out keeps dependency-owned memory private. Caller storage is valid for
/// count bytes; the result lock excludes concurrent release through the copy.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderCopy(
    token: u64,
    offset: u64,
    count: usize,
    output: *mut u8,
) -> i32 {
    if output.is_null() || count == 0 {
        return INVALID;
    }
    let Ok(state) = RESULTS.lock() else {
        return FAIL;
    };
    let Some(entry) = state.entries.iter().find(|entry| entry.token == token) else {
        return INVALID;
    };
    let Ok(offset) = usize::try_from(offset) else {
        return INVALID;
    };

    if offset > entry.code.len() || count > entry.code.len() - offset {
        return INVALID;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(entry.code.as_ptr().add(offset), output, count);
    }
    0
}
/// Copy the bytecode-declared structured strides for this compiled result.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeGetBufferStrides(
    token: u64, bytes: u32, output: *mut [u16; 64],
) -> i32 {
    if output.is_null() || bytes as usize != core::mem::size_of::<[u16; 64]>() {
        return INVALID;
    }
    let Ok(state) = RESULTS.lock() else { return FAIL; };
    let Some(entry) = state.entries.iter().find(|entry| entry.token == token) else { return INVALID; };
    if entry.srv_layouts.mixed!=0{return UNSUPPORTED;}
    unsafe { output.write_unaligned(entry.buffer_strides) };
    0
}
#[unsafe(no_mangle)]
pub extern "C" fn QemuLightningShaderRelease(token: u64) -> i32 {
    let Ok(mut state) = RESULTS.lock() else {
        return FAIL;
    };
    let Some(index) = state.entries.iter().position(|entry| entry.token == token) else {
        return INVALID;
    };
    state.entries.swap_remove(index);
    0
}
/// Keep this compiler dependency hermetic without mutating process environment.
/// GNU link wrapping routes unchanged upstream environment queries here, closing
/// shader replacement, debug-file and shader-dump paths for this private ABI.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn __wrap_vkd3d_get_env_var(
    _name: *const u8,
    output: *mut u8,
    size: usize,
) -> bool {
    if !output.is_null() && size != 0 {
        unsafe { output.write(0) };
    }
    false
}

/// The C adapter reports upstream enum values and operand observations only;
/// all subset policy is owned here in Rust.
#[unsafe(no_mangle)]
pub extern "C" fn ql_shader_admit_instruction(operation: u32, observations: u32) -> i32 {
    use shader_opcodes::*;
    i32::from(
        observations == 0
            && matches!(
                operation,
                VKD3DSIH_ADD
                    | VKD3DSIH_MOV
                    | VKD3DSIH_MUL
                    | VKD3DSIH_MAD
                    | VKD3DSIH_IADD
                    | VKD3DSIH_AND
                    | VKD3DSIH_OR
                    | VKD3DSIH_XOR
                    | VKD3DSIH_ISHL
                    | VKD3DSIH_USHR
                    | VKD3DSIH_ITOF
                    | VKD3DSIH_UTOF
                    | VKD3DSIH_FTOI
                    | VKD3DSIH_FTOU
                    | VKD3DSIH_RET
                    | VKD3DSIH_DCL_GLOBAL_FLAGS
                    | VKD3DSIH_DCL_TEMPS
                    | VKD3DSIH_DCL_INPUT
                    | VKD3DSIH_DCL_INPUT_SGV
                    | VKD3DSIH_DCL_INPUT_SIV
                    | VKD3DSIH_DCL_INPUT_PS
                    | VKD3DSIH_DCL_INPUT_PS_SGV
                    | VKD3DSIH_DCL_INPUT_PS_SIV
                    | VKD3DSIH_DCL_OUTPUT
                    | VKD3DSIH_DCL_OUTPUT_SGV
                    | VKD3DSIH_DCL_OUTPUT_SIV
                    | VKD3DSIH_DCL_THREAD_GROUP
                    | VKD3DSIH_DCL_IMMEDIATE_CONSTANT_BUFFER
            ),
    )
}

/// Binding masks use NativeBindingPlan array indices and share the result token lifetime.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeGetSampledBindings(token: u64, bytes: u32, output: *mut [u64; 2]) -> i32 {
    if output.is_null() || bytes != 16 { return INVALID; }
    let state = match RESULTS.lock() { Ok(s) => s, Err(_) => return FAIL };
    let Some(entry) = state.entries.iter().find(|e| e.token == token) else { return INVALID; };
    unsafe { output.write_unaligned([entry.sampled_images, entry.samplers]) };
    0
}

/// Images, samplers and descriptor-backed root CBVs, in binding-plan index order.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeGetDescriptorBindings(token: u64, bytes: u32, output: *mut [u64; 3]) -> i32 {
    if output.is_null() || bytes != 24 { return INVALID; }
    let state = match RESULTS.lock() { Ok(s) => s, Err(_) => return FAIL };
    let Some(entry) = state.entries.iter().find(|e| e.token == token) else { return INVALID; };
    unsafe { output.write_unaligned([entry.sampled_images, entry.samplers, entry.root_uniforms]) };
    0
}

/// Storage-SRV mask uses binding-plan indices and the original result lifetime.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeGetStorageBindings(token: u64, bytes: u32, output: *mut u64) -> i32 {
    if output.is_null() || bytes != 8 { return INVALID; }
    let state = match RESULTS.lock() { Ok(s) => s, Err(_) => return FAIL };
    let Some(entry) = state.entries.iter().find(|e| e.token == token) else { return INVALID; };
    unsafe { output.write_unaligned(entry.storage_srvs) };
    0
}

/// Compute storage writes and bounded buffers, in original binding-plan order.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeGetComputeBindings(token: u64, bytes: u32, output: *mut [u64;2]) -> i32 {
    if output.is_null() || bytes != 16 { return INVALID; }
    let state = match RESULTS.lock() { Ok(s) => s, Err(_) => return FAIL };
    let Some(entry) = state.entries.iter().find(|e| e.token == token) else { return INVALID; };
    unsafe { output.write_unaligned([entry.storage_uavs,entry.buffer_bounds]) };0
}

/// Storage images use a separate result-owned mask; old buffer getters and frames stay unchanged.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeGetStorageImageBindings(token:u64,bytes:u32,output:*mut u64)->i32{
    if output.is_null() || bytes!=8{return INVALID;}
    let state=match RESULTS.lock(){Ok(s)=>s,Err(_)=>return FAIL};
    let Some(entry)=state.entries.iter().find(|e|e.token==token)else{return INVALID;};
    unsafe{output.write_unaligned(entry.storage_images)};0
}

/// UAV counters use original binding-plan indices and the result token lifetime.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeGetCounterBindings(token:u64,bytes:u32,output:*mut u64)->i32 {
    if output.is_null() || bytes!=8{return INVALID;}
    let state=match RESULTS.lock(){Ok(s)=>s,Err(_)=>return FAIL};
    let Some(entry)=state.entries.iter().find(|e|e.token==token)else{return INVALID;};
    unsafe{output.write_unaligned(entry.counter_bindings)};0
}

/// Typed buffer scalar return classes; zero denotes raw/structured or unused.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeGetBufferFormats(token: u64,bytes: u32,output: *mut [u16;64]) -> i32 {
    if output.is_null() || bytes != 128 { return INVALID; }
    let state = match RESULTS.lock() { Ok(s)=>s,Err(_)=>return FAIL };
    let Some(entry)=state.entries.iter().find(|e|e.token==token) else{return INVALID;};
    if entry.srv_layouts.mixed!=0{return UNSUPPORTED;}
    unsafe { output.write_unaligned(entry.buffer_formats) };0
}

/// Copy declaration-range ownership while this compiled result is retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeGetSrvLayouts(token:u64,bytes:u32,output:*mut shader_native_contract::NativeSrvLayouts)->i32{
    if output.is_null() || bytes as usize!=core::mem::size_of::<shader_native_contract::NativeSrvLayouts>(){return INVALID;}
    let Ok(state)=RESULTS.lock()else{return FAIL;};
    let Some(entry)=state.entries.iter().find(|entry|entry.token==token)else{return INVALID;};
    if entry.srv_layouts.ranges[..entry.srv_layouts.count as usize].iter().any(|r|r.role()==shader_native_contract::SRV_LAYOUT_TEXEL || r.is_uav()){return UNSUPPORTED;}
    let mut legacy=entry.srv_layouts;let mut shapes=[0u16;64];
    for r in &legacy.ranges[..legacy.count as usize]{if r.reserved==shader_native_contract::SRV_LAYOUT_IMAGE{
        let previous=&mut shapes[r.binding as usize];if *previous!=0 && *previous!=r.stride{return UNSUPPORTED;}*previous=r.stride;
    }}
    legacy.version=shader_native_contract::SRV_LAYOUT_VERSION;
    for r in &mut legacy.ranges[..legacy.count as usize]{if r.reserved==shader_native_contract::SRV_LAYOUT_IMAGE{r.stride=0;}}
    unsafe{output.write_unaligned(legacy)};0
}

/// Sampler element requirements share the compiled-result token lifetime.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeGetSamplerModes(token:u64,bytes:u32,output:*mut shader_native_contract::NativeSamplerModes)->i32{
    if output.is_null() || bytes as usize!=core::mem::size_of::<shader_native_contract::NativeSamplerModes>(){return INVALID;}
    let Ok(state)=RESULTS.lock()else{return FAIL;};
    let Some(entry)=state.entries.iter().find(|entry|entry.token==token)else{return INVALID;};
    unsafe{output.write_unaligned(entry.sampler_modes)};0
}

/// Current resource ranges retain exact image shapes and typed texel namespaces.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeGetResourceLayouts(token:u64,bytes:u32,output:*mut shader_native_contract::NativeSrvLayouts)->i32{
    if output.is_null() || bytes as usize!=core::mem::size_of::<shader_native_contract::NativeSrvLayouts>(){return INVALID;}
    let Ok(state)=RESULTS.lock()else{return FAIL;};
    let Some(entry)=state.entries.iter().find(|entry|entry.token==token)else{return INVALID;};
    unsafe{output.write_unaligned(entry.srv_layouts)};0
}
