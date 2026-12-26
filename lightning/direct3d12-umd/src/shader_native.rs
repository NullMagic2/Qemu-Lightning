//! Module: lightning.direct3d12_umd.shader_native
//! Purpose: Snapshot real R0 token/signature input and own genuine compiler output.
//! Created: 2026-10-24
//! Architecture: Rust admits authoritative scalar system-value metadata only.
//! The patched upstream entry reuses its real scanner/parser/compiler. Callers
//! retain their native device/empty-root lease; this compiler sees no root handle.
use super::shader_contract::*;
use super::shader_native_contract::*;
use super::shader_native_fingerprint::UPSTREAM_PATCH_SHA256;
use super::shader_opcodes::*;
use super::{
    COMPILER, Metadata, OwnedCompilerOutput, Raw, ShaderResult, publish_compiled,
    publish_compiled_constants,
};

unsafe extern "C" {
    fn ql_shader_native_inspect_mapped(request:*const NativeRequest,plan:*const NativeBindingPlan,mappings:*const NativeLogicalBinding,count:u32,metadata:*mut Metadata,context:*mut core::ffi::c_void)->i32;
    fn ql_shader_native_translate_mapped(request:*const NativeRequest,plan:*const NativeBindingPlan,mappings:*const NativeLogicalBinding,count:u32,stream_output:*const NativeStreamOutputPlan,output:*mut Raw)->i32;

    fn ql_shader_native_declared_ranges(request:*const NativeRequest,capacity:u32,ranges:*mut NativeDeclaredRange,count:*mut u32)->i32;
    fn ql_shader_native_declared_buffer_srv_ranges(request:*const NativeRequest,capacity:u32,ranges:*mut NativeDeclaredRange,count:*mut u32)->i32;
    fn ql_shader_native_declared_srv_types(request:*const NativeRequest,capacity:u32,ranges:*mut NativeDeclaredSrv,count:*mut u32)->i32;
    fn ql_shader_native_inspect_bindings(
        request: *const NativeRequest,
        plan: *const NativeBindingPlan,
        metadata: *mut Metadata,
        proof: *mut core::ffi::c_void,
    ) -> i32;
    fn ql_shader_native_inspect_compute(request: *const NativeRequest, plan: *const NativeBindingPlan, metadata: *mut Metadata, context: *mut core::ffi::c_void) -> i32;
    fn ql_shader_native_inspect_sampled(request: *const NativeRequest, plan: *const NativeBindingPlan,
        metadata: *mut Metadata, proof: *mut core::ffi::c_void) -> i32;
    fn ql_shader_native_inspect_structured(
        request: *const NativeRequest,
        plan: *const NativeBindingPlan,
        metadata: *mut Metadata,
        proof: *mut core::ffi::c_void,
    ) -> i32;
    fn ql_shader_native_translate_bindings(
        request: *const NativeRequest,
        plan: *const NativeBindingPlan,
        output: *mut Raw,
    ) -> i32;
    fn ql_shader_native_inspect(
        request: *const NativeRequest,
        metadata: *mut Metadata,
        proof: *mut core::ffi::c_void,
    ) -> i32;
    fn ql_shader_native_translate(request: *const NativeRequest, output: *mut Raw) -> i32;
    fn ql_shader_native_translate_stream_output(request:*const NativeRequest,bindings:*const NativeBindingPlan,plan:*const NativeStreamOutputPlan,output:*mut Raw)->i32;
    fn ql_shader_native_translate_stage_io(
        request: *const NativeRequest,
        plan: *const NativeBindingPlan,
        output: *mut Raw,
    ) -> i32;
    fn ql_shader_native_inspect_constants(
        request: *const NativeRequest,
        plan: *const NativeConstantPlan,
        metadata: *mut Metadata,
        proof: *mut core::ffi::c_void,
    ) -> i32;
    fn ql_shader_native_translate_constants(
        request: *const NativeRequest,
        plan: *const NativeConstantPlan,
        output: *mut Raw,
    ) -> i32;
}

/// Discover register intervals before assigning the bounded physical interface.
/// Input and output ranges are valid, aligned and disjoint through return, as
/// with the native compile ABI. Only successful numeric snapshots are published.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeGetDeclaredRanges(
    request:*const NativeRequest,capacity:u32,output:*mut NativeDeclaredRange,count:*mut u32,
)->i32 {unsafe{declared_ranges_query(request,capacity,output,count,ql_shader_native_declared_ranges)}}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeGetDeclaredBufferSRVRanges(
    request:*const NativeRequest,capacity:u32,output:*mut NativeDeclaredRange,count:*mut u32,
)->i32 {unsafe{declared_ranges_query(request,capacity,output,count,ql_shader_native_declared_buffer_srv_ranges)}}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeGetDeclaredSRVTypes(
    request:*const NativeRequest,capacity:u32,output:*mut NativeDeclaredSrv,count:*mut u32,
)->i32 {unsafe{declared_ranges_query(request,capacity,output,count,ql_shader_native_declared_srv_types)}}
unsafe fn declared_ranges_query<T:Default+Clone>(
    request:*const NativeRequest,capacity:u32,output:*mut T,count:*mut u32,
    query:unsafe extern "C" fn(*const NativeRequest,u32,*mut T,*mut u32)->i32,
)->i32 {
    if request.is_null() || count.is_null() || (capacity!=0 && output.is_null()) || capacity>TOKEN_LIMIT{return INVALID;}
    let request=unsafe{request.read()};
    if request.version!=NATIVE_VERSION || request.bytes as usize!=core::mem::size_of::<NativeRequest>()
        || request.flags!=0 || request.reserved!=0 || !(TOKEN_MINIMUM..=TOKEN_LIMIT).contains(&request.token_count)
        || !matches!(request.stage,STAGE_VERTEX|STAGE_PIXEL|STAGE_COMPUTE|STAGE_GEOMETRY|STAGE_HULL|STAGE_DOMAIN){return INVALID;}
    let tokens=match unsafe{snapshot(request.tokens,request.token_count as usize)}{Ok(tokens)=>tokens,Err(status)=>return status};
    if tokens[1]!=request.token_count{return INVALID;}
    let owned=NativeRequest{tokens:tokens.as_ptr(),..request};
    let Ok(_compiler)=COMPILER.lock() else{return FAIL;};
    let mut required=0;
    if unsafe{query(&owned,0,core::ptr::null_mut(),&mut required)}<0{return INVALID;}
    if capacity==0{unsafe{count.write(required)};return 0;}
    if capacity<required{unsafe{count.write(required)};return 0x887a_0003u32 as i32;}
    let mut ranges=Vec::new();
    if ranges.try_reserve_exact(required as usize).is_err(){return NO_MEMORY;}
    ranges.resize(required as usize,T::default());
    let mut written=0;
    if unsafe{query(&owned,required,ranges.as_mut_ptr(),&mut written)}<0 || written!=required{return INVALID;}
    unsafe{core::ptr::copy_nonoverlapping(ranges.as_ptr(),output,required as usize);count.write(required)};
    0
}

const PIXEL_FLOW_LIMIT: usize = 16;
#[derive(Clone, Copy, Default)]
struct PixelFlowFrame {
    entry: [u32; REGISTER_LIMIT as usize],
    then_outputs: [u32; REGISTER_LIMIT as usize],
    has_else: bool,
}
struct BufferFormats([u16;64]);
impl Default for BufferFormats { fn default()->Self { Self([0;64]) } }
// SRV register identities span t0..t127 independently of the32 I/O registers.
struct SrvRegisters([u32;128]);
impl Default for SrvRegisters{fn default()->Self{Self([0;128])}}
impl core::ops::Deref for SrvRegisters{type Target=[u32];fn deref(&self)->&[u32]{&self.0}}
impl core::ops::DerefMut for SrvRegisters{fn deref_mut(&mut self)->&mut[u32]{&mut self.0}}
#[derive(Default)]
struct NativeProof {
    lod_images:u64,
    flow_depth: usize,
    flow_frames: [PixelFlowFrame; PIXEL_FLOW_LIMIT],
    inputs: [u32; REGISTER_LIMIT as usize],
    read_inputs: [u32; REGISTER_LIMIT as usize],
    explicit_hull_outputs:bool,
    stage_io: bool,
    sampled: bool,
    indexed_uniforms: bool,
    dynamic_constants: [bool; 32],
    image_bindings: SrvRegisters,
    image_registers: SrvRegisters,
    sampler_bindings: [u32; 32],
    sampler_registers: [u32; 32],
    image_ranges: SrvRegisters,
    image_used:SrvRegisters,
    image_shapes:SrvRegisters,
    sampler_ranges:[u32;32],
    sampler_comparison:[bool;32],
    sampler_used:[bool;32],
    sampled_images: u64,
    sampled_samplers: u64,
    root_uniforms: u64,
    storage_srvs: u64,
    storage_uavs: u64,
    storage_images:u64,
    storage_image_declarations:[bool;32],
    storage_image_shapes:[u16;32],
    compute_resources: bool,
    typed_buffers: bool,
    general_graphics: bool,
    geometry_stream_output: bool,
    tessellation:[u32;5],
    buffer_formats: BufferFormats,
    vertex_operations: bool,
    pixel_dot_products: bool,
    pixel_source_modifiers: bool,
    pixel_derivatives: bool,
    pixel_multi_output: bool,
    pixel_control_flow: bool,
    outputs: [u32; REGISTER_LIMIT as usize],
    written_outputs: [u32; REGISTER_LIMIT as usize],
    compute_group_declared: bool,
    pixel_phase: u32,
    pixel_flags_declared: bool,
    pixel_arithmetic: bool,
    pixel_math: bool,
    pixel_saturation: bool,
    pixel_temps_declared: bool,
    constant_plan: Option<NativeConstantPlan>,
    binding_plan: Option<NativeBindingPlan>,
    requirements: NativeBindingRequirements,
    constant_bindings: [u32; 32],
    constant_registers: [u32; 32],
    constant_vectors: [u32; 32],
    constant_ranges:[u32;32],
    srv_bindings: SrvRegisters,
    srv_registers: SrvRegisters,
    uav_bindings: [u32; 32],
    uav_registers: [u32; 32],
    uav_ranges:[u32;32],
    uav_formats:[u32;32],
    uav_used:[u32;32],
    uav_access:[u16;32],
    structured: bool,
    srv_strides: SrvRegisters,
    srv_formats: SrvRegisters,
    srv_used: SrvRegisters,
    srv_ranges: SrvRegisters,
    uav_strides: [u32; 32],
    stage: u32,
}

/// Exact-size caller-owned output storage is required; no pointer is retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeGetAbi(
    bytes: u32,
    output: *mut NativeAbi,
) -> i32 {
    if output.is_null() || bytes as usize != core::mem::size_of::<NativeAbi>() {
        return INVALID;
    }

    unsafe {
        output.write(NativeAbi {
            version: NATIVE_VERSION,
            bytes,
            stage_mask: NATIVE_STAGE_MASK,
            signature_limit: SIGNATURE_LIMIT,
            token_limit: TOKEN_LIMIT,
            input_limit: MAX_INPUT as u32,
            output_limit: MAX_OUTPUT as u32,
            semantics_version: SEMANTICS_VERSION,
            base_commit: COMPILER_COMMIT,
            integration_patch_sha256: UPSTREAM_PATCH_SHA256,
            alignment: 0,
        });
    }
    0
}

// Full32-bit execution is valid for these D3D11 minimum-precision hints.
fn promote_signature_precision(values:&mut [NativeSignature])->bool {
    for p in values {
        let valid=match p.minimum_precision {
            0=>true,1|2=>p.component_type==COMPONENT_FLOAT,
            4=>p.component_type==COMPONENT_SINT,5=>p.component_type==COMPONENT_UINT,_=>false,
        };
        if !valid{return false;}p.minimum_precision=PRECISION_DEFAULT;
    }true
}

fn signature_valid(signature: &NativeSignature, input: bool) -> bool {
    if signature.register >= REGISTER_LIMIT || signature.minimum_precision != PRECISION_DEFAULT {
        return false;
    }

    if input {
        if signature.system_value == SYSTEM_NONE {
            matches!(signature.mask, 1 | 3 | 7 | 15)
                && matches!(
                    signature.component_type,
                    COMPONENT_FLOAT | COMPONENT_UINT | COMPONENT_SINT
                )
        } else {
            matches!(
                signature.system_value,
                SYSTEM_VERTEX_ID | SYSTEM_INSTANCE_ID
            ) && signature.mask == MASK_SCALAR
                && signature.component_type == COMPONENT_UINT
        }
    } else {
        (signature.system_value == SYSTEM_POSITION
            && signature.mask == MASK_VECTOR4
            && signature.component_type == COMPONENT_FLOAT)
            || (signature.system_value == SYSTEM_LAYER
                && signature.mask == MASK_SCALAR
                && signature.component_type == COMPONENT_UINT)
    }
}

fn signatures_valid(stage: u32, input: &[NativeSignature], output: &[NativeSignature]) -> bool {
    if stage == STAGE_COMPUTE {
        return input.is_empty() && output.is_empty();
    }

    // Original R0 has no TARGET system-value enum. The admitted constant PS
    // has no input and exactly one unnamed float4 output in actual register o0.
    if stage == STAGE_PIXEL {
        return input.is_empty()
            && output.len() == 1
            && output[0].system_value == SYSTEM_NONE
            && output[0].register == PIXEL_COLOR_REGISTER
            && output[0].mask == MASK_VECTOR4
            && output[0].component_type == COMPONENT_FLOAT
            && output[0].minimum_precision == PRECISION_DEFAULT;
    }
    if stage != STAGE_VERTEX
        || !(1..=2).contains(&output.len())
        || output
            .iter()
            .filter(|s| s.system_value == SYSTEM_POSITION)
            .count()
            != 1
    {
        return false;
    }

    for (values, is_input) in [(input, true), (output, false)] {
        for (index, signature) in values.iter().enumerate() {
            if !signature_valid(signature, is_input)
                || values[..index].iter().any(|previous| {
                    previous.register == signature.register
                        || (signature.system_value != SYSTEM_NONE
                            && previous.system_value == signature.system_value)
                })
            {
                return false;
            }
        }
    }
    true
}

fn implicit_pixel_output(p:&NativeSignature)->bool {
    p.register==u32::MAX && p.system_value==SYSTEM_NONE && p.mask==1 && matches!(p.component_type,COMPONENT_UINT|COMPONENT_FLOAT) && p.minimum_precision==PRECISION_DEFAULT
}

fn distance_system(value:u32)->bool {matches!(value,SYSTEM_CLIP_DISTANCE|SYSTEM_CULL_DISTANCE)}
fn distance_io(entry:&mut u32,signature:&NativeSignature,used:u32){
    add_native_io(entry,signature.system_value,signature.mask,COMPONENT_FLOAT,used);
}
fn stage_io_signatures_policy(
    stage: u32,
    input: &[NativeSignature],
    output: &[NativeSignature],
    multi_output: bool,
    general: bool,
) -> bool {
    if !matches!(stage, STAGE_VERTEX | STAGE_PIXEL) && !(general && matches!(stage,STAGE_GEOMETRY|STAGE_HULL|STAGE_DOMAIN)) {
        return false;
    }
    if stage == STAGE_PIXEL && !(general && output.is_empty()) {
        let valid = if general {
            output.iter().filter(|p|!implicit_pixel_output(p)).count()<=8 && output.iter().all(|p|implicit_pixel_output(p) || (p.register<8 && p.system_value==SYSTEM_NONE && matches!(p.mask,1|3|7|15) && matches!(p.component_type,COMPONENT_FLOAT|COMPONENT_UINT|COMPONENT_SINT)))
        } else if multi_output {
            (1..=8).contains(&output.len())
                && output.iter().any(|p| p.register == 0 && p.mask == 15)
                && output.iter().all(|p| {
                    p.register < 8
                        && p.system_value == SYSTEM_NONE
                        && matches!(p.mask, 1 | 3 | 7 | 15)
                        && p.component_type == COMPONENT_FLOAT
                })
        } else {
            output.len() == 1 && signatures_valid(stage, &[], output)
        };
        if !valid {
            return false;
        }
    }
    if matches!(stage,STAGE_VERTEX|STAGE_GEOMETRY|STAGE_HULL|STAGE_DOMAIN)
        && output.iter().filter(|p|p.system_value==SYSTEM_POSITION).count()>1
    {
        return false;
    }
    for (values, is_input) in [(input, true), (output, false)] {
        if values.iter().filter(|p|distance_system(p.system_value)).map(|p|p.mask.count_ones()).sum::<u32>()>8{return false;}
        for (i, p) in values.iter().enumerate() {
            if general && p.system_value==SYSTEM_NONE && !(stage==STAGE_VERTEX && is_input) && !(stage==STAGE_PIXEL && !is_input) {
                if p.register>=REGISTER_LIMIT || p.mask==0 || p.mask>15 || p.minimum_precision!=PRECISION_DEFAULT || !matches!(p.component_type,COMPONENT_UINT|COMPONENT_SINT|COMPONENT_FLOAT)
                    || values[..i].iter().any(|q|q.register==p.register && q.mask&p.mask!=0){return false;}
                continue;
            }
            if general && distance_system(p.system_value){
                if (stage==STAGE_VERTEX && is_input) || (stage==STAGE_PIXEL && !is_input)
                    || p.register>=REGISTER_LIMIT || p.mask==0 || p.mask>15 || p.component_type!=COMPONENT_FLOAT || p.minimum_precision!=PRECISION_DEFAULT
                    || values[..i].iter().any(|q|q.register==p.register && q.mask&p.mask!=0){return false;}
                continue;
            }
            // GS PrimitiveID has no per-vertex register in the original R0
            // signature. GSInstanceID is encoded directly in its operand type.
            if general && matches!(stage,STAGE_GEOMETRY|STAGE_HULL|STAGE_DOMAIN) && is_input && p.system_value==SYSTEM_PRIMITIVE_ID {
                if p.register!=u32::MAX || !matches!(p.mask,0|1) || p.component_type!=COMPONENT_UINT || p.minimum_precision!=PRECISION_DEFAULT || values[..i].iter().any(|q|q.system_value==SYSTEM_PRIMITIVE_ID){return false;}
                continue;
            }
            if general && stage==STAGE_PIXEL && !is_input && implicit_pixel_output(p) {
                if values[..i].iter().any(|q|implicit_pixel_output(q) && q.component_type==p.component_type){return false;}
                continue;
            }
            if p.register >= REGISTER_LIMIT
                || p.minimum_precision != PRECISION_DEFAULT
                || values[..i].iter().any(|q| {
                    (q.register == p.register && (!general || (stage==STAGE_VERTEX && is_input) || (stage==STAGE_PIXEL && !is_input) || q.mask&p.mask!=0))
                        || (p.system_value != SYSTEM_NONE && q.system_value == p.system_value)
                })
            {
                return false;
            }
            let generic = p.system_value == SYSTEM_NONE
                && matches!(p.mask, 1 | 3 | 7 | 15)
                && matches!(
                    p.component_type,
                    COMPONENT_FLOAT | COMPONENT_UINT | COMPONENT_SINT
                );
            let valid = if stage == STAGE_VERTEX && is_input {
                signature_valid(p, true)
            } else if matches!(stage,STAGE_PIXEL|STAGE_GEOMETRY|STAGE_HULL|STAGE_DOMAIN) && is_input {
                generic
                    || (p.system_value == SYSTEM_POSITION
                        && p.mask == 15
                        && p.component_type == COMPONENT_FLOAT)
                    || (general && p.system_value == SYSTEM_FRONT_FACE && p.mask.is_power_of_two() && p.mask<=8 && p.component_type == COMPONENT_UINT)
                    || (general && stage==STAGE_PIXEL && matches!(p.system_value,SYSTEM_PRIMITIVE_ID|SYSTEM_SAMPLE_INDEX|SYSTEM_VIEWPORT) && p.mask.is_power_of_two() && p.mask<=8 && p.component_type==COMPONENT_UINT)
            } else if matches!(stage,STAGE_VERTEX|STAGE_GEOMETRY|STAGE_HULL|STAGE_DOMAIN) {
                generic || signature_valid(p, false)
                    || (general && stage==STAGE_GEOMETRY && matches!(p.system_value,SYSTEM_PRIMITIVE_ID|SYSTEM_VIEWPORT) && p.mask.is_power_of_two() && p.mask<=8 && p.component_type==COMPONENT_UINT)
            } else {
                true
            };
            if !valid {
                return false;
            }
        }
    }
    true
}

unsafe fn snapshot<T: Copy>(input: *const T, count: usize) -> Result<Vec<T>, i32> {
    let mut result = Vec::new();

    if count != 0 {
        if input.is_null() || !(input as usize).is_multiple_of(core::mem::align_of::<T>()) {
            return Err(INVALID);
        }

        result.try_reserve_exact(count).map_err(|_| NO_MEMORY)?;
        result.extend_from_slice(unsafe { core::slice::from_raw_parts(input, count) });
    }
    Ok(result)
}

/// All pointer ranges are valid, aligned, immutable and disjoint through return.
/// Native owner must retain a real same-device supported empty root during call.
/// This entry never accepts guessed HLSL semantic names or retained caller data.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompile(
    request: *const NativeRequest,
    result_bytes: u32,
    output: *mut ShaderResult,
) -> i32 {
    unsafe {
        compile_native(
            request,
            None,
            None,
            core::ptr::null_mut(),
            result_bytes,
            output,
            false,
            false,
            false,
            false,
            false,
            core::ptr::null_mut(),
            false,
            false,
            false,
            false,
            false,
        )
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompileConstants(
    request: *const NativeRequest,
    plan_bytes: u32,
    plan: *const NativeConstantPlan,
    result_bytes: u32,
    output: *mut ShaderResult,
) -> i32 {
    if plan.is_null()
        || !(plan as usize).is_multiple_of(core::mem::align_of::<NativeConstantPlan>())
        || plan_bytes as usize != core::mem::size_of::<NativeConstantPlan>()
    {
        return INVALID;
    }
    let plan = unsafe { plan.read() };
    if !plan.valid() {
        return INVALID;
    }
    unsafe {
        compile_native(
            request,
            Some(plan),
            None,
            core::ptr::null_mut(),
            result_bytes,
            output,
            false,
            false,
            false,
            false,
            false,
            core::ptr::null_mut(),
            false,
            false,
            false,
            false,
            false,
        )
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompileBindings(
    request: *const NativeRequest,
    plan_bytes: u32,
    plan: *const NativeBindingPlan,
    result_bytes: u32,
    output: *mut ShaderResult,
    requirements_bytes: u32,
    requirements: *mut NativeBindingRequirements,
) -> i32 {
    if plan.is_null()
        || requirements.is_null()
        || !(plan as usize).is_multiple_of(core::mem::align_of::<NativeBindingPlan>())
        || !(requirements as usize)
            .is_multiple_of(core::mem::align_of::<NativeBindingRequirements>())
        || plan_bytes as usize != core::mem::size_of::<NativeBindingPlan>()
        || requirements_bytes as usize != core::mem::size_of::<NativeBindingRequirements>()
    {
        return INVALID;
    }
    let plan = unsafe { plan.read() };
    if !plan.valid() {
        return INVALID;
    }
    unsafe {
        compile_native(
            request,
            None,
            Some(plan),
            requirements,
            result_bytes,
            output,
            false,
            false,
            false,
            false,
            false,
            core::ptr::null_mut(),
            false,
            false,
            false,
            false,
            false,
        )
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompileRootBuffers(
    request: *const NativeRequest,
    plan_bytes: u32,
    plan: *const NativeBindingPlan,
    result_bytes: u32,
    output: *mut ShaderResult,
    requirements_bytes: u32,
    requirements: *mut NativeBindingRequirements,
) -> i32 {
    if plan.is_null()
        || requirements.is_null()
        || !(plan as usize).is_multiple_of(core::mem::align_of::<NativeBindingPlan>())
        || !(requirements as usize)
            .is_multiple_of(core::mem::align_of::<NativeBindingRequirements>())
        || plan_bytes as usize != core::mem::size_of::<NativeBindingPlan>()
        || requirements_bytes as usize != core::mem::size_of::<NativeBindingRequirements>()
    {
        return INVALID;
    }
    let plan = unsafe { plan.read() };
    if !plan.valid_root_buffers() {
        return INVALID;
    }
    unsafe {
        compile_native(
            request,
            None,
            Some(plan),
            requirements,
            result_bytes,
            output,
            false,
            false,
            false,
            false,
            false,
            core::ptr::null_mut(),
            false,
            false,
            false,
            false,
            false,
        )
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompileStorageBindings(
    request: *const NativeRequest,
    plan_bytes: u32,
    plan: *const NativeBindingPlan,
    result_bytes: u32,
    output: *mut ShaderResult,
    requirements_bytes: u32,
    requirements: *mut NativeBindingRequirements,
) -> i32 {
    if plan.is_null()
        || requirements.is_null()
        || !(plan as usize).is_multiple_of(core::mem::align_of::<NativeBindingPlan>())
        || !(requirements as usize)
            .is_multiple_of(core::mem::align_of::<NativeBindingRequirements>())
        || plan_bytes as usize != core::mem::size_of::<NativeBindingPlan>()
        || requirements_bytes as usize != core::mem::size_of::<NativeBindingRequirements>()
    {
        return INVALID;
    }
    let plan = unsafe { plan.read() };
    if !plan.valid_storage_bindings() {
        return INVALID;
    }
    unsafe {
        compile_native(
            request,
            None,
            Some(plan),
            requirements,
            result_bytes,
            output,
            false,
            false,
            false,
            false,
            false,
            core::ptr::null_mut(),
            false,
            false,
            false,
            false,
            false,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompileStructuredBindings(
    request: *const NativeRequest,
    plan_bytes: u32,
    plan: *const NativeStructuredPlan,
    result_bytes: u32,
    output: *mut ShaderResult,
    requirements_bytes: u32,
    requirements: *mut NativeBindingRequirements,
) -> i32 {
    if plan.is_null()
        || requirements.is_null()
        || (plan as usize) % core::mem::align_of::<NativeStructuredPlan>() != 0
        || (requirements as usize) % core::mem::align_of::<NativeBindingRequirements>() != 0
        || plan_bytes as usize != core::mem::size_of::<NativeStructuredPlan>()
        || requirements_bytes as usize != core::mem::size_of::<NativeBindingRequirements>()
    {
        return INVALID;
    }
    let plan = unsafe { plan.read() };
    if !plan.valid() {
        return INVALID;
    }
    unsafe {
        compile_native(
            request,
            None,
            Some(plan.bindings),
            requirements,
            result_bytes,
            output,
            true,
            false,
            false,
            false,
            false,
            core::ptr::null_mut(),
            false,
            false,
            false,
            false,
            false,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompileDescriptorTables(
    request: *const NativeRequest,
    plan_bytes: u32,
    plan: *const NativeTablePlan,
    result_bytes: u32,
    output: *mut ShaderResult,
    requirements_bytes: u32,
    requirements: *mut NativeBindingRequirements,
) -> i32 {
    if plan.is_null()
        || requirements.is_null()
        || (plan as usize) % core::mem::align_of::<NativeTablePlan>() != 0
        || (requirements as usize) % core::mem::align_of::<NativeBindingRequirements>() != 0
        || plan_bytes as usize != core::mem::size_of::<NativeTablePlan>()
        || requirements_bytes as usize != core::mem::size_of::<NativeBindingRequirements>()
    {
        return INVALID;
    }
    let plan = unsafe { plan.read() };
    if !plan.valid() {
        return INVALID;
    }
    unsafe {
        compile_native(
            request,
            None,
            Some(plan.bindings),
            requirements,
            result_bytes,
            output,
            true,
            true,
            false,
            false,
            false,
            core::ptr::null_mut(),
            false,
            false,
            false,
            false,
            false,
        )
    }
}

/// Explicit new pixel arithmetic protocol. It reuses the existing exact-sized
/// version1 root binding frame; callers must negotiate feature256. Older entry
/// points do not accept any of these new pixel programs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompilePixelArithmetic(
    request: *const NativeRequest,
    plan_bytes: u32,
    plan: *const NativeTablePlan,
    result_bytes: u32,
    output: *mut ShaderResult,
    requirements_bytes: u32,
    requirements: *mut NativeBindingRequirements,
) -> i32 {
    if request.is_null()
        || plan.is_null()
        || requirements.is_null()
        || !(plan as usize).is_multiple_of(core::mem::align_of::<NativeTablePlan>())
        || !(requirements as usize)
            .is_multiple_of(core::mem::align_of::<NativeBindingRequirements>())
        || plan_bytes as usize != core::mem::size_of::<NativeTablePlan>()
        || requirements_bytes as usize != core::mem::size_of::<NativeBindingRequirements>()
    {
        return INVALID;
    }
    if unsafe { request.read() }.stage != STAGE_PIXEL {
        return UNSUPPORTED;
    }
    let plan = unsafe { plan.read() };
    if !plan.valid() {
        return INVALID;
    }
    unsafe {
        compile_native(
            request,
            None,
            Some(plan.bindings),
            requirements,
            result_bytes,
            output,
            true,
            true,
            true,
            false,
            false,
            core::ptr::null_mut(),
            false,
            false,
            false,
            false,
            false,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompilePixelMath(
    request: *const NativeRequest,
    plan_bytes: u32,
    plan: *const NativeTablePlan,
    result_bytes: u32,
    output: *mut ShaderResult,
    requirements_bytes: u32,
    requirements: *mut NativeBindingRequirements,
) -> i32 {
    if request.is_null()
        || plan.is_null()
        || requirements.is_null()
        || !(plan as usize).is_multiple_of(core::mem::align_of::<NativeTablePlan>())
        || !(requirements as usize)
            .is_multiple_of(core::mem::align_of::<NativeBindingRequirements>())
        || plan_bytes as usize != core::mem::size_of::<NativeTablePlan>()
        || requirements_bytes as usize != core::mem::size_of::<NativeBindingRequirements>()
    {
        return INVALID;
    }
    if unsafe { request.read() }.stage != STAGE_PIXEL {
        return UNSUPPORTED;
    }
    let plan = unsafe { plan.read() };
    if !plan.valid() {
        return INVALID;
    }
    unsafe {
        compile_native(
            request,
            None,
            Some(plan.bindings),
            requirements,
            result_bytes,
            output,
            true,
            true,
            true,
            true,
            false,
            core::ptr::null_mut(),
            false,
            false,
            false,
            false,
            false,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompilePixelSaturation(
    request: *const NativeRequest,
    plan_bytes: u32,
    plan: *const NativeTablePlan,
    result_bytes: u32,
    output: *mut ShaderResult,
    requirements_bytes: u32,
    requirements: *mut NativeBindingRequirements,
) -> i32 {
    if request.is_null()
        || plan.is_null()
        || requirements.is_null()
        || !(plan as usize).is_multiple_of(core::mem::align_of::<NativeTablePlan>())
        || !(requirements as usize)
            .is_multiple_of(core::mem::align_of::<NativeBindingRequirements>())
        || plan_bytes as usize != core::mem::size_of::<NativeTablePlan>()
        || requirements_bytes as usize != core::mem::size_of::<NativeBindingRequirements>()
    {
        return INVALID;
    }
    if unsafe { request.read() }.stage != STAGE_PIXEL {
        return UNSUPPORTED;
    }
    let plan = unsafe { plan.read() };
    if !plan.valid() {
        return INVALID;
    }
    unsafe {
        compile_native(
            request,
            None,
            Some(plan.bindings),
            requirements,
            result_bytes,
            output,
            true,
            true,
            true,
            true,
            true,
            core::ptr::null_mut(),
            false,
            false,
            false,
            false,
            false,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompileStageIo(
    request: *const NativeRequest,
    plan_bytes: u32,
    plan: *const NativeTablePlan,
    result_bytes: u32,
    output: *mut ShaderResult,
    requirements_bytes: u32,
    requirements: *mut NativeIoRequirements,
) -> i32 {
    if request.is_null()
        || output.is_null()
        || !(request as usize).is_multiple_of(core::mem::align_of::<NativeRequest>())
        || !(output as usize).is_multiple_of(core::mem::align_of::<ShaderResult>())
        || result_bytes as usize != core::mem::size_of::<ShaderResult>()
        || plan.is_null()
        || requirements.is_null()
        || !(plan as usize).is_multiple_of(core::mem::align_of::<NativeTablePlan>())
        || !(requirements as usize).is_multiple_of(core::mem::align_of::<NativeIoRequirements>())
        || plan_bytes as usize != core::mem::size_of::<NativeTablePlan>()
        || requirements_bytes as usize != core::mem::size_of::<NativeIoRequirements>()
    {
        return INVALID;
    }
    let snapshot = unsafe { request.read() };
    // A new explicit frame has disjoint result/IO storage. Check extents before
    // publication; aliasing cannot overwrite a live compiler-owned token or an
    // immutable request/plan. Older entry points keep their existing contracts.
    let output_ranges = [
        (output as usize, core::mem::size_of::<ShaderResult>()),
        (
            requirements as usize,
            core::mem::size_of::<NativeIoRequirements>(),
        ),
    ];
    let inputs = [
        (request as usize, core::mem::size_of::<NativeRequest>()),
        (plan as usize, core::mem::size_of::<NativeTablePlan>()),
        (snapshot.tokens as usize, snapshot.token_count as usize * 4),
        (
            snapshot.inputs as usize,
            snapshot.input_count as usize * core::mem::size_of::<NativeSignature>(),
        ),
        (
            snapshot.outputs as usize,
            snapshot.output_count as usize * core::mem::size_of::<NativeSignature>(),
        ),
    ];
    let overlaps = |a: (usize, usize), b: (usize, usize)| {
        if a.1 == 0 || b.1 == 0 {
            return false;
        }
        match (a.0.checked_add(a.1), b.0.checked_add(b.1)) {
            (Some(a_end), Some(b_end)) => a.0 < b_end && b.0 < a_end,
            _ => true,
        }
    };
    if overlaps(output_ranges[0], output_ranges[1])
        || output_ranges
            .iter()
            .any(|a| inputs.iter().any(|b| overlaps(*a, *b)))
    {
        return INVALID;
    }
    if !matches!(snapshot.stage, STAGE_VERTEX | STAGE_PIXEL) {
        return UNSUPPORTED;
    }
    let plan = unsafe { plan.read() };
    if !plan.valid() {
        return INVALID;
    }
    let mut resources = NativeBindingRequirements::default();
    unsafe {
        compile_native(
            request,
            None,
            Some(plan.bindings),
            &mut resources,
            result_bytes,
            output,
            true,
            true,
            true,
            true,
            true,
            requirements,
            false,
            false,
            false,
            false,
            false,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompileVertexPointSize(
    request: *const NativeRequest,
    plan_bytes: u32,
    plan: *const NativeTablePlan,
    result_bytes: u32,
    output: *mut ShaderResult,
    requirements_bytes: u32,
    requirements: *mut NativeIoRequirements,
) -> i32 {
    if request.is_null()
        || output.is_null()
        || !(request as usize).is_multiple_of(core::mem::align_of::<NativeRequest>())
        || !(output as usize).is_multiple_of(core::mem::align_of::<ShaderResult>())
        || result_bytes as usize != core::mem::size_of::<ShaderResult>()
        || plan.is_null()
        || requirements.is_null()
        || !(plan as usize).is_multiple_of(core::mem::align_of::<NativeTablePlan>())
        || !(requirements as usize).is_multiple_of(core::mem::align_of::<NativeIoRequirements>())
        || plan_bytes as usize != core::mem::size_of::<NativeTablePlan>()
        || requirements_bytes as usize != core::mem::size_of::<NativeIoRequirements>()
    {
        return INVALID;
    }
    let snapshot = unsafe { request.read() };
    // A new explicit frame has disjoint result/IO storage. Check extents before
    // publication; aliasing cannot overwrite a live compiler-owned token or an
    // immutable request/plan. Older entry points keep their existing contracts.
    let output_ranges = [
        (output as usize, core::mem::size_of::<ShaderResult>()),
        (
            requirements as usize,
            core::mem::size_of::<NativeIoRequirements>(),
        ),
    ];
    let inputs = [
        (request as usize, core::mem::size_of::<NativeRequest>()),
        (plan as usize, core::mem::size_of::<NativeTablePlan>()),
        (snapshot.tokens as usize, snapshot.token_count as usize * 4),
        (
            snapshot.inputs as usize,
            snapshot.input_count as usize * core::mem::size_of::<NativeSignature>(),
        ),
        (
            snapshot.outputs as usize,
            snapshot.output_count as usize * core::mem::size_of::<NativeSignature>(),
        ),
    ];
    let overlaps = |a: (usize, usize), b: (usize, usize)| {
        if a.1 == 0 || b.1 == 0 {
            return false;
        }
        match (a.0.checked_add(a.1), b.0.checked_add(b.1)) {
            (Some(a_end), Some(b_end)) => a.0 < b_end && b.0 < a_end,
            _ => true,
        }
    };
    if overlaps(output_ranges[0], output_ranges[1])
        || output_ranges
            .iter()
            .any(|a| inputs.iter().any(|b| overlaps(*a, *b)))
    {
        return INVALID;
    }
    if snapshot.stage != STAGE_VERTEX {
        return UNSUPPORTED;
    }
    let plan = unsafe { plan.read() };
    if !plan.valid() {
        return INVALID;
    }
    let mut resources = NativeBindingRequirements::default();
    unsafe {
        compile_native_transformed(
            request,
            None,
            Some(plan.bindings),
            &mut resources,
            result_bytes,
            output,
            true,
            true,
            true,
            true,
            true,
            requirements,
            false,
            false,
            false,
            false,
            false,
            false,
            true,
            false,
            false,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompileVertexOperations(
    request: *const NativeRequest,
    plan_bytes: u32,
    plan: *const NativeTablePlan,
    result_bytes: u32,
    output: *mut ShaderResult,
    requirements_bytes: u32,
    requirements: *mut NativeIoRequirements,
) -> i32 {
    if request.is_null()
        || output.is_null()
        || !(request as usize).is_multiple_of(core::mem::align_of::<NativeRequest>())
        || !(output as usize).is_multiple_of(core::mem::align_of::<ShaderResult>())
        || result_bytes as usize != core::mem::size_of::<ShaderResult>()
        || plan.is_null()
        || requirements.is_null()
        || !(plan as usize).is_multiple_of(core::mem::align_of::<NativeTablePlan>())
        || !(requirements as usize).is_multiple_of(core::mem::align_of::<NativeIoRequirements>())
        || plan_bytes as usize != core::mem::size_of::<NativeTablePlan>()
        || requirements_bytes as usize != core::mem::size_of::<NativeIoRequirements>()
    {
        return INVALID;
    }
    let snapshot = unsafe { request.read() };
    // A new explicit frame has disjoint result/IO storage. Check extents before
    // publication; aliasing cannot overwrite a live compiler-owned token or an
    // immutable request/plan. Older entry points keep their existing contracts.
    let output_ranges = [
        (output as usize, core::mem::size_of::<ShaderResult>()),
        (
            requirements as usize,
            core::mem::size_of::<NativeIoRequirements>(),
        ),
    ];
    let inputs = [
        (request as usize, core::mem::size_of::<NativeRequest>()),
        (plan as usize, core::mem::size_of::<NativeTablePlan>()),
        (snapshot.tokens as usize, snapshot.token_count as usize * 4),
        (
            snapshot.inputs as usize,
            snapshot.input_count as usize * core::mem::size_of::<NativeSignature>(),
        ),
        (
            snapshot.outputs as usize,
            snapshot.output_count as usize * core::mem::size_of::<NativeSignature>(),
        ),
    ];
    let overlaps = |a: (usize, usize), b: (usize, usize)| {
        if a.1 == 0 || b.1 == 0 {
            return false;
        }
        match (a.0.checked_add(a.1), b.0.checked_add(b.1)) {
            (Some(a_end), Some(b_end)) => a.0 < b_end && b.0 < a_end,
            _ => true,
        }
    };
    if overlaps(output_ranges[0], output_ranges[1])
        || output_ranges
            .iter()
            .any(|a| inputs.iter().any(|b| overlaps(*a, *b)))
    {
        return INVALID;
    }
    if snapshot.stage != STAGE_VERTEX {
        return UNSUPPORTED;
    }
    let plan = unsafe { plan.read() };
    if !plan.valid() {
        return INVALID;
    }
    let mut resources = NativeBindingRequirements::default();
    unsafe {
        compile_native_transformed(
            request,
            None,
            Some(plan.bindings),
            &mut resources,
            result_bytes,
            output,
            true,
            true,
            true,
            true,
            true,
            requirements,
            false,
            false,
            false,
            false,
            false,
            false,
            true,
            true,
            false,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompileVertexControlFlow(
    request: *const NativeRequest,
    plan_bytes: u32,
    plan: *const NativeTablePlan,
    result_bytes: u32,
    output: *mut ShaderResult,
    requirements_bytes: u32,
    requirements: *mut NativeIoRequirements,
) -> i32 {
    if request.is_null()
        || output.is_null()
        || !(request as usize).is_multiple_of(core::mem::align_of::<NativeRequest>())
        || !(output as usize).is_multiple_of(core::mem::align_of::<ShaderResult>())
        || result_bytes as usize != core::mem::size_of::<ShaderResult>()
        || plan.is_null()
        || requirements.is_null()
        || !(plan as usize).is_multiple_of(core::mem::align_of::<NativeTablePlan>())
        || !(requirements as usize).is_multiple_of(core::mem::align_of::<NativeIoRequirements>())
        || plan_bytes as usize != core::mem::size_of::<NativeTablePlan>()
        || requirements_bytes as usize != core::mem::size_of::<NativeIoRequirements>()
    {
        return INVALID;
    }
    let snapshot = unsafe { request.read() };
    // A new explicit frame has disjoint result/IO storage. Check extents before
    // publication; aliasing cannot overwrite a live compiler-owned token or an
    // immutable request/plan. Older entry points keep their existing contracts.
    let output_ranges = [
        (output as usize, core::mem::size_of::<ShaderResult>()),
        (
            requirements as usize,
            core::mem::size_of::<NativeIoRequirements>(),
        ),
    ];
    let inputs = [
        (request as usize, core::mem::size_of::<NativeRequest>()),
        (plan as usize, core::mem::size_of::<NativeTablePlan>()),
        (snapshot.tokens as usize, snapshot.token_count as usize * 4),
        (
            snapshot.inputs as usize,
            snapshot.input_count as usize * core::mem::size_of::<NativeSignature>(),
        ),
        (
            snapshot.outputs as usize,
            snapshot.output_count as usize * core::mem::size_of::<NativeSignature>(),
        ),
    ];
    let overlaps = |a: (usize, usize), b: (usize, usize)| {
        if a.1 == 0 || b.1 == 0 {
            return false;
        }
        match (a.0.checked_add(a.1), b.0.checked_add(b.1)) {
            (Some(a_end), Some(b_end)) => a.0 < b_end && b.0 < a_end,
            _ => true,
        }
    };
    if overlaps(output_ranges[0], output_ranges[1])
        || output_ranges
            .iter()
            .any(|a| inputs.iter().any(|b| overlaps(*a, *b)))
    {
        return INVALID;
    }
    if snapshot.stage != STAGE_VERTEX {
        return UNSUPPORTED;
    }
    let plan = unsafe { plan.read() };
    if !plan.valid() {
        return INVALID;
    }
    let mut resources = NativeBindingRequirements::default();
    unsafe {
        compile_native_transformed(
            request,
            None,
            Some(plan.bindings),
            &mut resources,
            result_bytes,
            output,
            true,
            true,
            true,
            true,
            true,
            requirements,
            false,
            false,
            false,
            false,
            false,
            false,
            true,
            true,
            true,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompilePixelDotProducts(
    request: *const NativeRequest,
    plan_bytes: u32,
    plan: *const NativeTablePlan,
    result_bytes: u32,
    output: *mut ShaderResult,
    requirements_bytes: u32,
    requirements: *mut NativeIoRequirements,
) -> i32 {
    if request.is_null()
        || output.is_null()
        || !(request as usize).is_multiple_of(core::mem::align_of::<NativeRequest>())
        || !(output as usize).is_multiple_of(core::mem::align_of::<ShaderResult>())
        || result_bytes as usize != core::mem::size_of::<ShaderResult>()
        || plan.is_null()
        || requirements.is_null()
        || !(plan as usize).is_multiple_of(core::mem::align_of::<NativeTablePlan>())
        || !(requirements as usize).is_multiple_of(core::mem::align_of::<NativeIoRequirements>())
        || plan_bytes as usize != core::mem::size_of::<NativeTablePlan>()
        || requirements_bytes as usize != core::mem::size_of::<NativeIoRequirements>()
    {
        return INVALID;
    }
    let snapshot = unsafe { request.read() };
    // A new explicit frame has disjoint result/IO storage. Check extents before
    // publication; aliasing cannot overwrite a live compiler-owned token or an
    // immutable request/plan. Older entry points keep their existing contracts.
    let output_ranges = [
        (output as usize, core::mem::size_of::<ShaderResult>()),
        (
            requirements as usize,
            core::mem::size_of::<NativeIoRequirements>(),
        ),
    ];
    let inputs = [
        (request as usize, core::mem::size_of::<NativeRequest>()),
        (plan as usize, core::mem::size_of::<NativeTablePlan>()),
        (snapshot.tokens as usize, snapshot.token_count as usize * 4),
        (
            snapshot.inputs as usize,
            snapshot.input_count as usize * core::mem::size_of::<NativeSignature>(),
        ),
        (
            snapshot.outputs as usize,
            snapshot.output_count as usize * core::mem::size_of::<NativeSignature>(),
        ),
    ];
    let overlaps = |a: (usize, usize), b: (usize, usize)| {
        if a.1 == 0 || b.1 == 0 {
            return false;
        }
        match (a.0.checked_add(a.1), b.0.checked_add(b.1)) {
            (Some(a_end), Some(b_end)) => a.0 < b_end && b.0 < a_end,
            _ => true,
        }
    };
    if overlaps(output_ranges[0], output_ranges[1])
        || output_ranges
            .iter()
            .any(|a| inputs.iter().any(|b| overlaps(*a, *b)))
    {
        return INVALID;
    }
    if snapshot.stage != STAGE_PIXEL {
        return UNSUPPORTED;
    }
    let plan = unsafe { plan.read() };
    if !plan.valid() {
        return INVALID;
    }
    let mut resources = NativeBindingRequirements::default();
    unsafe {
        compile_native(
            request,
            None,
            Some(plan.bindings),
            &mut resources,
            result_bytes,
            output,
            true,
            true,
            true,
            true,
            true,
            requirements,
            true,
            false,
            false,
            false,
            false,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompilePixelSourceModifiers(
    request: *const NativeRequest,
    plan_bytes: u32,
    plan: *const NativeTablePlan,
    result_bytes: u32,
    output: *mut ShaderResult,
    requirements_bytes: u32,
    requirements: *mut NativeIoRequirements,
) -> i32 {
    if request.is_null()
        || output.is_null()
        || !(request as usize).is_multiple_of(core::mem::align_of::<NativeRequest>())
        || !(output as usize).is_multiple_of(core::mem::align_of::<ShaderResult>())
        || result_bytes as usize != core::mem::size_of::<ShaderResult>()
        || plan.is_null()
        || requirements.is_null()
        || !(plan as usize).is_multiple_of(core::mem::align_of::<NativeTablePlan>())
        || !(requirements as usize).is_multiple_of(core::mem::align_of::<NativeIoRequirements>())
        || plan_bytes as usize != core::mem::size_of::<NativeTablePlan>()
        || requirements_bytes as usize != core::mem::size_of::<NativeIoRequirements>()
    {
        return INVALID;
    }
    let snapshot = unsafe { request.read() };
    // A new explicit frame has disjoint result/IO storage. Check extents before
    // publication; aliasing cannot overwrite a live compiler-owned token or an
    // immutable request/plan. Older entry points keep their existing contracts.
    let output_ranges = [
        (output as usize, core::mem::size_of::<ShaderResult>()),
        (
            requirements as usize,
            core::mem::size_of::<NativeIoRequirements>(),
        ),
    ];
    let inputs = [
        (request as usize, core::mem::size_of::<NativeRequest>()),
        (plan as usize, core::mem::size_of::<NativeTablePlan>()),
        (snapshot.tokens as usize, snapshot.token_count as usize * 4),
        (
            snapshot.inputs as usize,
            snapshot.input_count as usize * core::mem::size_of::<NativeSignature>(),
        ),
        (
            snapshot.outputs as usize,
            snapshot.output_count as usize * core::mem::size_of::<NativeSignature>(),
        ),
    ];
    let overlaps = |a: (usize, usize), b: (usize, usize)| {
        if a.1 == 0 || b.1 == 0 {
            return false;
        }
        match (a.0.checked_add(a.1), b.0.checked_add(b.1)) {
            (Some(a_end), Some(b_end)) => a.0 < b_end && b.0 < a_end,
            _ => true,
        }
    };
    if overlaps(output_ranges[0], output_ranges[1])
        || output_ranges
            .iter()
            .any(|a| inputs.iter().any(|b| overlaps(*a, *b)))
    {
        return INVALID;
    }
    if snapshot.stage != STAGE_PIXEL {
        return UNSUPPORTED;
    }
    let plan = unsafe { plan.read() };
    if !plan.valid() {
        return INVALID;
    }
    let mut resources = NativeBindingRequirements::default();
    unsafe {
        compile_native(
            request,
            None,
            Some(plan.bindings),
            &mut resources,
            result_bytes,
            output,
            true,
            true,
            true,
            true,
            true,
            requirements,
            true,
            true,
            false,
            false,
            false,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompilePixelDerivatives(
    request: *const NativeRequest,
    plan_bytes: u32,
    plan: *const NativeTablePlan,
    result_bytes: u32,
    output: *mut ShaderResult,
    requirements_bytes: u32,
    requirements: *mut NativeIoRequirements,
) -> i32 {
    if request.is_null()
        || output.is_null()
        || !(request as usize).is_multiple_of(core::mem::align_of::<NativeRequest>())
        || !(output as usize).is_multiple_of(core::mem::align_of::<ShaderResult>())
        || result_bytes as usize != core::mem::size_of::<ShaderResult>()
        || plan.is_null()
        || requirements.is_null()
        || !(plan as usize).is_multiple_of(core::mem::align_of::<NativeTablePlan>())
        || !(requirements as usize).is_multiple_of(core::mem::align_of::<NativeIoRequirements>())
        || plan_bytes as usize != core::mem::size_of::<NativeTablePlan>()
        || requirements_bytes as usize != core::mem::size_of::<NativeIoRequirements>()
    {
        return INVALID;
    }
    let snapshot = unsafe { request.read() };
    // A new explicit frame has disjoint result/IO storage. Check extents before
    // publication; aliasing cannot overwrite a live compiler-owned token or an
    // immutable request/plan. Older entry points keep their existing contracts.
    let output_ranges = [
        (output as usize, core::mem::size_of::<ShaderResult>()),
        (
            requirements as usize,
            core::mem::size_of::<NativeIoRequirements>(),
        ),
    ];
    let inputs = [
        (request as usize, core::mem::size_of::<NativeRequest>()),
        (plan as usize, core::mem::size_of::<NativeTablePlan>()),
        (snapshot.tokens as usize, snapshot.token_count as usize * 4),
        (
            snapshot.inputs as usize,
            snapshot.input_count as usize * core::mem::size_of::<NativeSignature>(),
        ),
        (
            snapshot.outputs as usize,
            snapshot.output_count as usize * core::mem::size_of::<NativeSignature>(),
        ),
    ];
    let overlaps = |a: (usize, usize), b: (usize, usize)| {
        if a.1 == 0 || b.1 == 0 {
            return false;
        }
        match (a.0.checked_add(a.1), b.0.checked_add(b.1)) {
            (Some(a_end), Some(b_end)) => a.0 < b_end && b.0 < a_end,
            _ => true,
        }
    };
    if overlaps(output_ranges[0], output_ranges[1])
        || output_ranges
            .iter()
            .any(|a| inputs.iter().any(|b| overlaps(*a, *b)))
    {
        return INVALID;
    }
    if snapshot.stage != STAGE_PIXEL {
        return UNSUPPORTED;
    }
    let plan = unsafe { plan.read() };
    if !plan.valid() {
        return INVALID;
    }
    let mut resources = NativeBindingRequirements::default();
    unsafe {
        compile_native(
            request,
            None,
            Some(plan.bindings),
            &mut resources,
            result_bytes,
            output,
            true,
            true,
            true,
            true,
            true,
            requirements,
            true,
            true,
            true,
            false,
            false,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompilePixelMultiOutput(
    request: *const NativeRequest,
    plan_bytes: u32,
    plan: *const NativeTablePlan,
    result_bytes: u32,
    output: *mut ShaderResult,
    requirements_bytes: u32,
    requirements: *mut NativeIoRequirements,
) -> i32 {
    if request.is_null()
        || output.is_null()
        || !(request as usize).is_multiple_of(core::mem::align_of::<NativeRequest>())
        || !(output as usize).is_multiple_of(core::mem::align_of::<ShaderResult>())
        || result_bytes as usize != core::mem::size_of::<ShaderResult>()
        || plan.is_null()
        || requirements.is_null()
        || !(plan as usize).is_multiple_of(core::mem::align_of::<NativeTablePlan>())
        || !(requirements as usize).is_multiple_of(core::mem::align_of::<NativeIoRequirements>())
        || plan_bytes as usize != core::mem::size_of::<NativeTablePlan>()
        || requirements_bytes as usize != core::mem::size_of::<NativeIoRequirements>()
    {
        return INVALID;
    }
    let snapshot = unsafe { request.read() };
    // A new explicit frame has disjoint result/IO storage. Check extents before
    // publication; aliasing cannot overwrite a live compiler-owned token or an
    // immutable request/plan. Older entry points keep their existing contracts.
    let output_ranges = [
        (output as usize, core::mem::size_of::<ShaderResult>()),
        (
            requirements as usize,
            core::mem::size_of::<NativeIoRequirements>(),
        ),
    ];
    let inputs = [
        (request as usize, core::mem::size_of::<NativeRequest>()),
        (plan as usize, core::mem::size_of::<NativeTablePlan>()),
        (snapshot.tokens as usize, snapshot.token_count as usize * 4),
        (
            snapshot.inputs as usize,
            snapshot.input_count as usize * core::mem::size_of::<NativeSignature>(),
        ),
        (
            snapshot.outputs as usize,
            snapshot.output_count as usize * core::mem::size_of::<NativeSignature>(),
        ),
    ];
    let overlaps = |a: (usize, usize), b: (usize, usize)| {
        if a.1 == 0 || b.1 == 0 {
            return false;
        }
        match (a.0.checked_add(a.1), b.0.checked_add(b.1)) {
            (Some(a_end), Some(b_end)) => a.0 < b_end && b.0 < a_end,
            _ => true,
        }
    };
    if overlaps(output_ranges[0], output_ranges[1])
        || output_ranges
            .iter()
            .any(|a| inputs.iter().any(|b| overlaps(*a, *b)))
    {
        return INVALID;
    }
    if snapshot.stage != STAGE_PIXEL {
        return UNSUPPORTED;
    }
    let plan = unsafe { plan.read() };
    if !plan.valid() {
        return INVALID;
    }
    let mut resources = NativeBindingRequirements::default();
    unsafe {
        compile_native(
            request,
            None,
            Some(plan.bindings),
            &mut resources,
            result_bytes,
            output,
            true,
            true,
            true,
            true,
            true,
            requirements,
            true,
            true,
            true,
            true,
            false,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompilePixelControlFlow(
    request: *const NativeRequest,
    plan_bytes: u32,
    plan: *const NativeTablePlan,
    result_bytes: u32,
    output: *mut ShaderResult,
    requirements_bytes: u32,
    requirements: *mut NativeIoRequirements,
) -> i32 {
    if request.is_null()
        || output.is_null()
        || !(request as usize).is_multiple_of(core::mem::align_of::<NativeRequest>())
        || !(output as usize).is_multiple_of(core::mem::align_of::<ShaderResult>())
        || result_bytes as usize != core::mem::size_of::<ShaderResult>()
        || plan.is_null()
        || requirements.is_null()
        || !(plan as usize).is_multiple_of(core::mem::align_of::<NativeTablePlan>())
        || !(requirements as usize).is_multiple_of(core::mem::align_of::<NativeIoRequirements>())
        || plan_bytes as usize != core::mem::size_of::<NativeTablePlan>()
        || requirements_bytes as usize != core::mem::size_of::<NativeIoRequirements>()
    {
        return INVALID;
    }
    let snapshot = unsafe { request.read() };
    // A new explicit frame has disjoint result/IO storage. Check extents before
    // publication; aliasing cannot overwrite a live compiler-owned token or an
    // immutable request/plan. Older entry points keep their existing contracts.
    let output_ranges = [
        (output as usize, core::mem::size_of::<ShaderResult>()),
        (
            requirements as usize,
            core::mem::size_of::<NativeIoRequirements>(),
        ),
    ];
    let inputs = [
        (request as usize, core::mem::size_of::<NativeRequest>()),
        (plan as usize, core::mem::size_of::<NativeTablePlan>()),
        (snapshot.tokens as usize, snapshot.token_count as usize * 4),
        (
            snapshot.inputs as usize,
            snapshot.input_count as usize * core::mem::size_of::<NativeSignature>(),
        ),
        (
            snapshot.outputs as usize,
            snapshot.output_count as usize * core::mem::size_of::<NativeSignature>(),
        ),
    ];
    let overlaps = |a: (usize, usize), b: (usize, usize)| {
        if a.1 == 0 || b.1 == 0 {
            return false;
        }
        match (a.0.checked_add(a.1), b.0.checked_add(b.1)) {
            (Some(a_end), Some(b_end)) => a.0 < b_end && b.0 < a_end,
            _ => true,
        }
    };
    if overlaps(output_ranges[0], output_ranges[1])
        || output_ranges
            .iter()
            .any(|a| inputs.iter().any(|b| overlaps(*a, *b)))
    {
        return INVALID;
    }
    if snapshot.stage != STAGE_PIXEL {
        return UNSUPPORTED;
    }
    let plan = unsafe { plan.read() };
    if !plan.valid() {
        return INVALID;
    }
    let mut resources = NativeBindingRequirements::default();
    unsafe {
        compile_native(
            request,
            None,
            Some(plan.bindings),
            &mut resources,
            result_bytes,
            output,
            true,
            true,
            true,
            true,
            true,
            requirements,
            true,
            true,
            true,
            true,
            true,
        )
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompilePixelCoverage(
    request: *const NativeRequest,
    plan_bytes: u32,
    plan: *const NativeTablePlan,
    result_bytes: u32,
    output: *mut ShaderResult,
    requirements_bytes: u32,
    requirements: *mut NativeIoRequirements,
) -> i32 {
    if request.is_null()
        || output.is_null()
        || !(request as usize).is_multiple_of(core::mem::align_of::<NativeRequest>())
        || !(output as usize).is_multiple_of(core::mem::align_of::<ShaderResult>())
        || result_bytes as usize != core::mem::size_of::<ShaderResult>()
        || plan.is_null()
        || requirements.is_null()
        || !(plan as usize).is_multiple_of(core::mem::align_of::<NativeTablePlan>())
        || !(requirements as usize).is_multiple_of(core::mem::align_of::<NativeIoRequirements>())
        || plan_bytes as usize != core::mem::size_of::<NativeTablePlan>()
        || requirements_bytes as usize != core::mem::size_of::<NativeIoRequirements>()
    {
        return INVALID;
    }
    let snapshot = unsafe { request.read() };
    // A new explicit frame has disjoint result/IO storage. Check extents before
    // publication; aliasing cannot overwrite a live compiler-owned token or an
    // immutable request/plan. Older entry points keep their existing contracts.
    let output_ranges = [
        (output as usize, core::mem::size_of::<ShaderResult>()),
        (
            requirements as usize,
            core::mem::size_of::<NativeIoRequirements>(),
        ),
    ];
    let inputs = [
        (request as usize, core::mem::size_of::<NativeRequest>()),
        (plan as usize, core::mem::size_of::<NativeTablePlan>()),
        (snapshot.tokens as usize, snapshot.token_count as usize * 4),
        (
            snapshot.inputs as usize,
            snapshot.input_count as usize * core::mem::size_of::<NativeSignature>(),
        ),
        (
            snapshot.outputs as usize,
            snapshot.output_count as usize * core::mem::size_of::<NativeSignature>(),
        ),
    ];
    let overlaps = |a: (usize, usize), b: (usize, usize)| {
        if a.1 == 0 || b.1 == 0 {
            return false;
        }
        match (a.0.checked_add(a.1), b.0.checked_add(b.1)) {
            (Some(a_end), Some(b_end)) => a.0 < b_end && b.0 < a_end,
            _ => true,
        }
    };
    if overlaps(output_ranges[0], output_ranges[1])
        || output_ranges
            .iter()
            .any(|a| inputs.iter().any(|b| overlaps(*a, *b)))
    {
        return INVALID;
    }
    if snapshot.stage != STAGE_PIXEL {
        return UNSUPPORTED;
    }
    let plan = unsafe { plan.read() };
    if !plan.valid() {
        return INVALID;
    }
    let mut resources = NativeBindingRequirements::default();
    unsafe {
        compile_native_coverage(
            request,
            None,
            Some(plan.bindings),
            &mut resources,
            result_bytes,
            output,
            true,
            true,
            true,
            true,
            true,
            requirements,
            true,
            true,
            true,
            true,
            true,
            true,
        )
    }
}

unsafe fn compile_native(
    request: *const NativeRequest,
    constant_plan: Option<NativeConstantPlan>,
    binding_plan: Option<NativeBindingPlan>,
    requirements: *mut NativeBindingRequirements,
    result_bytes: u32,
    output: *mut ShaderResult,
    structured: bool,
    descriptor_tables: bool,
    pixel_arithmetic: bool,
    pixel_math: bool,
    pixel_saturation: bool,
    io_requirements: *mut NativeIoRequirements,
    pixel_dot_products: bool,
    pixel_source_modifiers: bool,
    pixel_derivatives: bool,
    pixel_multi_output: bool,
    pixel_control_flow: bool,
) -> i32 {
    unsafe {
        compile_native_coverage(
            request,
            constant_plan,
            binding_plan,
            requirements,
            result_bytes,
            output,
            structured,
            descriptor_tables,
            pixel_arithmetic,
            pixel_math,
            pixel_saturation,
            io_requirements,
            pixel_dot_products,
            pixel_source_modifiers,
            pixel_derivatives,
            pixel_multi_output,
            pixel_control_flow,
            false,
        )
    }
}
unsafe fn compile_native_coverage(
    request: *const NativeRequest,
    constant_plan: Option<NativeConstantPlan>,
    binding_plan: Option<NativeBindingPlan>,
    requirements: *mut NativeBindingRequirements,
    result_bytes: u32,
    output: *mut ShaderResult,
    structured: bool,
    descriptor_tables: bool,
    pixel_arithmetic: bool,
    pixel_math: bool,
    pixel_saturation: bool,
    io_requirements: *mut NativeIoRequirements,
    pixel_dot_products: bool,
    pixel_source_modifiers: bool,
    pixel_derivatives: bool,
    pixel_multi_output: bool,
    pixel_control_flow: bool,
    pixel_coverage: bool,
) -> i32 {
    unsafe {
        compile_native_transformed(
            request,
            constant_plan,
            binding_plan,
            requirements,
            result_bytes,
            output,
            structured,
            descriptor_tables,
            pixel_arithmetic,
            pixel_math,
            pixel_saturation,
            io_requirements,
            pixel_dot_products,
            pixel_source_modifiers,
            pixel_derivatives,
            pixel_multi_output,
            pixel_control_flow,
            pixel_coverage,
            false,
            false,
            false,
        )
    }
}
unsafe fn compile_native_transformed(
    request: *const NativeRequest,
    constant_plan: Option<NativeConstantPlan>,
    binding_plan: Option<NativeBindingPlan>,
    requirements: *mut NativeBindingRequirements,
    result_bytes: u32,
    output: *mut ShaderResult,
    structured: bool,
    descriptor_tables: bool,
    pixel_arithmetic: bool,
    pixel_math: bool,
    pixel_saturation: bool,
    io_requirements: *mut NativeIoRequirements,
    pixel_dot_products: bool,
    pixel_source_modifiers: bool,
    pixel_derivatives: bool,
    pixel_multi_output: bool,
    pixel_control_flow: bool,
    pixel_coverage: bool,
    vertex_point_size: bool,
    vertex_operations: bool,
    vertex_control_flow: bool,
) -> i32 {
    unsafe { compile_native_with_sampling(
        request,
        constant_plan,
        binding_plan,
        requirements,
        result_bytes,
        output,
        structured,
        descriptor_tables,
        pixel_arithmetic,
        pixel_math,
        pixel_saturation,
        io_requirements,
        pixel_dot_products,
        pixel_source_modifiers,
        pixel_derivatives,
        pixel_multi_output,
        pixel_control_flow,
        pixel_coverage,
        vertex_point_size,
        vertex_operations,
        vertex_control_flow,
        false, false, false, false, false, None,
    ) }
}
unsafe fn compile_native_with_sampling(
    request: *const NativeRequest,
    constant_plan: Option<NativeConstantPlan>,
    binding_plan: Option<NativeBindingPlan>,
    requirements: *mut NativeBindingRequirements,
    result_bytes: u32,
    output: *mut ShaderResult,
    structured: bool,
    descriptor_tables: bool,
    pixel_arithmetic: bool,
    pixel_math: bool,
    pixel_saturation: bool,
    io_requirements: *mut NativeIoRequirements,
    pixel_dot_products: bool,
    pixel_source_modifiers: bool,
    pixel_derivatives: bool,
    pixel_multi_output: bool,
    pixel_control_flow: bool,
    pixel_coverage: bool,
    vertex_point_size: bool,
    vertex_operations: bool,
    vertex_control_flow: bool,
    sampled: bool,
    indexed_uniforms: bool,
    compute_resources: bool,
    typed_buffers: bool,
    general_graphics: bool,
    stream_output:Option<NativeStreamOutputPlan>,
) -> i32 {
    unsafe{compile_native_mapped_with_sampling(request,constant_plan,binding_plan,requirements,result_bytes,output,structured,descriptor_tables,pixel_arithmetic,pixel_math,pixel_saturation,io_requirements,pixel_dot_products,pixel_source_modifiers,pixel_derivatives,pixel_multi_output,pixel_control_flow,pixel_coverage,vertex_point_size,vertex_operations,vertex_control_flow,sampled,indexed_uniforms,compute_resources,typed_buffers,general_graphics,stream_output,None)}
}
unsafe fn compile_native_mapped_with_sampling(
    request: *const NativeRequest,
    constant_plan: Option<NativeConstantPlan>,
    binding_plan: Option<NativeBindingPlan>,
    requirements: *mut NativeBindingRequirements,
    result_bytes: u32,
    output: *mut ShaderResult,
    structured: bool,
    descriptor_tables: bool,
    pixel_arithmetic: bool,
    pixel_math: bool,
    pixel_saturation: bool,
    io_requirements: *mut NativeIoRequirements,
    pixel_dot_products: bool,
    pixel_source_modifiers: bool,
    pixel_derivatives: bool,
    pixel_multi_output: bool,
    pixel_control_flow: bool,
    pixel_coverage: bool,
    vertex_point_size: bool,
    vertex_operations: bool,
    vertex_control_flow: bool,
    sampled: bool,
    indexed_uniforms: bool,
    compute_resources: bool,
    typed_buffers: bool,
    general_graphics: bool,
    stream_output:Option<NativeStreamOutputPlan>,
    logical_map:Option<&[NativeLogicalBinding]>,
) -> i32 {
    if request.is_null()
        || output.is_null()
        || result_bytes as usize != core::mem::size_of::<ShaderResult>()
    {
        return INVALID;
    }

    let request = unsafe { request.read() };

    if request.version != NATIVE_VERSION
        || request.bytes as usize != core::mem::size_of::<NativeRequest>()
        || request.flags != 0
        || request.reserved != 0
        || request.patch_reserved!=0 || request.patch_count>SIGNATURE_LIMIT
        || (!matches!(request.stage,STAGE_HULL|STAGE_DOMAIN) && request.patch_count!=0)
        || !(TOKEN_MINIMUM..=TOKEN_LIMIT).contains(&request.token_count)
        || request.input_count > SIGNATURE_LIMIT
        || request.output_count > SIGNATURE_LIMIT
    {
        return INVALID;
    }

    if !matches!(request.stage, STAGE_VERTEX | STAGE_PIXEL | STAGE_COMPUTE) && !(general_graphics && matches!(request.stage,STAGE_GEOMETRY|STAGE_HULL|STAGE_DOMAIN)) {
        return UNSUPPORTED;
    }

    let mut tokens = match unsafe { snapshot(request.tokens, request.token_count as usize) } {
        Ok(value) => value,
        Err(status) => return status,
    };

    if tokens[1] != request.token_count {
        return INVALID;
    }

    let mut input = match unsafe { snapshot(request.inputs, request.input_count as usize) } {
        Ok(value) => value,
        Err(status) => return status,
    };
    let mut output_signatures =
        match unsafe { snapshot(request.outputs, request.output_count as usize) } {
            Ok(value) => value,
            Err(status) => return status,
        };

    if !promote_signature_precision(&mut input) || !promote_signature_precision(&mut output_signatures){return UNSUPPORTED;}
    if stream_output.is_some(){let mut unique=Vec::new();for p in output_signatures{if !unique.contains(&p){unique.push(p);}}output_signatures=unique;}
    if !(if io_requirements.is_null() {
        signatures_valid(request.stage, &input, &output_signatures)
    } else {
        stage_io_signatures_policy(
            request.stage,
            &input,
            &output_signatures,
            pixel_multi_output,
            general_graphics,
        )
    }) {
        return UNSUPPORTED;
    }

    let mut patches=match unsafe{snapshot(request.patches,request.patch_count as usize)}{Ok(p)=>p,Err(e)=>return e};
    if !promote_signature_precision(&mut patches){return UNSUPPORTED;}
    for (i,p) in patches.iter().enumerate(){
        if !valid_patch_signature(p) || patches[..i].iter().any(|q|q.register==p.register && q.mask&p.mask!=0){return UNSUPPORTED;}
    }
    let Ok(_compiler) = COMPILER.lock() else {
        return FAIL;
    };
    unsafe extern "C"{fn ql_shader_native_promote_precision(tokens:*mut u32,count:u32,output_count:*mut u32)->i32;}
    let mut count=0;let status=unsafe{ql_shader_native_promote_precision(tokens.as_mut_ptr(),tokens.len()as u32,&mut count)};
    if status<0{return UNSUPPORTED;}
    if count<2 || count as usize>tokens.len(){return FAIL;}tokens.truncate(count as usize);
    let owned = NativeRequest {
        patches:patches.as_ptr(),
        tokens: tokens.as_ptr(),
        token_count:tokens.len()as u32,
        inputs: input.as_ptr(),
        outputs: output_signatures.as_ptr(),
        output_count: output_signatures.len() as u32,
        ..request
    };
    let mut metadata = Metadata::default();
    let mut proof = NativeProof {
        constant_plan,
        binding_plan,
        stage: request.stage,
        structured,
        pixel_arithmetic: (pixel_arithmetic && request.stage == STAGE_PIXEL)
            || (vertex_operations && request.stage == STAGE_VERTEX),
        pixel_math: (pixel_math && request.stage == STAGE_PIXEL)
            || (vertex_operations && request.stage == STAGE_VERTEX),
        pixel_saturation: (pixel_saturation && request.stage == STAGE_PIXEL)
            || (vertex_operations && request.stage == STAGE_VERTEX),
        stage_io: !io_requirements.is_null(),
        sampled,
        indexed_uniforms,
        compute_resources,
        typed_buffers,
        general_graphics,
        geometry_stream_output: stream_output.is_some(),
        vertex_operations: vertex_operations && request.stage == STAGE_VERTEX,
        pixel_dot_products: (pixel_dot_products && request.stage == STAGE_PIXEL)
            || (vertex_operations && request.stage == STAGE_VERTEX),
        pixel_source_modifiers: (pixel_source_modifiers && request.stage == STAGE_PIXEL)
            || (vertex_operations && request.stage == STAGE_VERTEX),
        pixel_derivatives: pixel_derivatives && request.stage == STAGE_PIXEL,
        pixel_multi_output: pixel_multi_output && request.stage == STAGE_PIXEL,
        pixel_control_flow: (pixel_control_flow && request.stage == STAGE_PIXEL)
            || (vertex_control_flow && request.stage == STAGE_VERTEX),
        ..NativeProof::default()
    };
    if matches!(request.stage,STAGE_HULL|STAGE_DOMAIN){
        for p in &input{if p.register<REGISTER_LIMIT{proof.inputs[p.register as usize]|=p.mask;}}
        for p in &output_signatures{if p.register<REGISTER_LIMIT{proof.outputs[p.register as usize]|=p.mask;}}
    }
    let status = unsafe {
        if let Some(plan) = binding_plan.as_ref() {
            if let Some(mapping)=logical_map {
                ql_shader_native_inspect_mapped(&owned,plan,mapping.as_ptr(),mapping.len() as u32,&mut metadata,(&mut proof as *mut NativeProof).cast())
            } else if compute_resources || general_graphics {
                ql_shader_native_inspect_compute(&owned,plan,&mut metadata,(&mut proof as *mut NativeProof).cast())
            } else if sampled {
                ql_shader_native_inspect_sampled(&owned, plan, &mut metadata, (&mut proof as *mut NativeProof).cast())
            } else if structured {
                ql_shader_native_inspect_structured(
                    &owned,
                    plan,
                    &mut metadata,
                    (&mut proof as *mut NativeProof).cast(),
                )
            } else {
                ql_shader_native_inspect_bindings(
                    &owned,
                    plan,
                    &mut metadata,
                    (&mut proof as *mut NativeProof).cast(),
                )
            }
        } else {
            match constant_plan.as_ref() {
                Some(plan) => ql_shader_native_inspect_constants(
                    &owned,
                    plan,
                    &mut metadata,
                    (&mut proof as *mut NativeProof).cast(),
                ),
                None => ql_shader_native_inspect(
                    &owned,
                    &mut metadata,
                    (&mut proof as *mut NativeProof).cast(),
                ),
            }
        }
    };

    if status < 0 {
        return FAIL;
    }

    // The Windows runtime supplies SM4.0 graphics programs during device setup.
    let supported_model = (metadata.major == SHADER_MODEL_MAJOR
        && (SHADER_MODEL_MINOR..=SHADER_MODEL_MAX_MINOR).contains(&metadata.minor))
        || (metadata.major == 4 && metadata.minor == 0
            && matches!(request.stage, STAGE_VERTEX | STAGE_PIXEL | STAGE_GEOMETRY));
    if metadata.stage != request.stage
        || !supported_model
        || metadata.restricted != 0
    {
        
        return UNSUPPORTED;
    }

    if request.stage == STAGE_COMPUTE && !proof.compute_group_declared {
        return UNSUPPORTED;
    }

    if !general_graphics && (request.stage == STAGE_PIXEL || proof.vertex_operations)
        && (proof.pixel_phase != PIXEL_FINISHED || proof.flow_depth != 0)
    {
        return UNSUPPORTED;
    }
    if !general_graphics && matches!(request.stage, STAGE_VERTEX | STAGE_PIXEL) {
        for signature in &output_signatures {
            let register = signature.register as usize;
            let declared = proof.outputs[register];
            if (io_requirements.is_null() && declared != signature.mask)
                || proof.written_outputs[register] != declared
            {
                return UNSUPPORTED;
            }
        }
    }
    if !general_graphics && proof.pixel_multi_output && (proof.outputs[0] != 15 || proof.written_outputs[0] != 15) {
        return UNSUPPORTED;
    }
    // Resource types share logical root indices, not physical descriptors.
    // A descriptor used as both an image and a buffer must occupy disjoint
    // register intervals; a live heap slot cannot hold both resource classes.
    let active_mixed_arrays=proof.sampled_images & proof.storage_srvs;
    let mut mixed_arrays=0u64;
    if let Some(plan)=binding_plan.as_ref(){for i in 0..plan.count as usize{if plan.bindings[i].kind==BINDING_IMAGE_ARRAY && proof.image_bindings.contains(&(i as u32+1)) && proof.srv_bindings.contains(&(i as u32+1)){mixed_arrays|=1u64<<i;}}}
    if let Some(plan)=binding_plan.as_ref(){
        for i in 0..plan.count as usize {
            if mixed_arrays&(1u64<<i)==0{continue;}
            if plan.bindings[i].kind!=BINDING_IMAGE_ARRAY{return UNSUPPORTED;}
            for image in 0..128 {
                if proof.image_bindings[image]!=i as u32+1{continue;}
                for buffer in 0..128 {
                    if proof.srv_bindings[buffer]==i as u32+1
                        && u64::from(proof.image_registers[image])<u64::from(proof.srv_registers[buffer])+u64::from(proof.srv_ranges[buffer].max(1))
                        && u64::from(proof.srv_registers[buffer])<u64::from(proof.image_registers[image])+u64::from(proof.image_ranges[image].max(1)){return UNSUPPORTED;}
                }
            }
        }
    }
    // Per-element layouts retain raw/structured strides and typed formats.
    // Typed declarations retain Vulkan texel formats; raw/structured views use DWORD storage.
    let mut compiled = OwnedCompilerOutput::default();
    compiled.sampled = sampled;
    compiled.mixed_arrays=mixed_arrays;
    compiled.sampled_images = proof.sampled_images;
    compiled.samplers = proof.sampled_samplers;
    compiled.root_uniforms = proof.root_uniforms;
    compiled.storage_srvs = proof.storage_srvs;
    compiled.storage_uavs = proof.storage_uavs;
    // One physical binding has one descriptor type. The native projection
    // already separates UAV declaration intervals from the same logical table.
    if proof.storage_images&proof.storage_uavs!=0{return UNSUPPORTED;}
    compiled.storage_images=proof.storage_images;
    compiled.buffer_formats = proof.buffer_formats.0;
    let comparison_metadata=(0..32).filter(|&i|proof.sampler_used[i]&&(proof.sampler_comparison[i]||proof.lod_images!=0))
        .fold(0u64,|mask,i|mask|(1u64<<(proof.sampler_bindings[i]-1)));
    if compute_resources || general_graphics || proof.sampled_images!=0 {
        compiled.buffer_bounds = (if compute_resources || general_graphics{proof.storage_srvs | proof.storage_uavs}else{0}) | proof.sampled_images | proof.storage_images | comparison_metadata;
        let plan = binding_plan.as_ref().unwrap();
        for (i,p) in plan.bindings[..plan.count as usize].iter().enumerate() {
            if proof.uav_bindings.iter().enumerate().any(|(id,&b)|b==i as u32+1 && proof.uav_formats[id]!=0 && !proof.storage_image_declarations[id] && proof.uav_used[id]!=0){compiled.uav_texel_bindings|=1u64<<p.offset;}
            if proof.srv_bindings.iter().enumerate().any(|(id,&b)|b==i as u32+1 && proof.srv_formats[id]!=0 && proof.srv_used[id]!=0){compiled.texel_bindings|=1u64<<p.offset;}
            if compiled.buffer_bounds & (1u64 << i) != 0 { compiled.bounds_bindings |= 1u64 << p.offset; }
            if proof.sampled_images & (1u64<<i)!=0{compiled.image_metadata_bindings|=1u64<<p.offset;}
            if proof.storage_images & (1u64<<i)!=0{compiled.storage_image_metadata_bindings|=1u64<<p.offset;}
        }
    }
    for (bindings, strides) in [(&proof.srv_bindings[..], &proof.srv_strides[..]), (&proof.uav_bindings[..], &proof.uav_strides[..])] {
        for (&binding, &stride) in bindings.iter().zip(strides) {
            if binding != 0 {
                compiled.buffer_strides[binding as usize - 1] = stride as u16;
            }
        }
    }
    let mut layouts=NativeSrvLayouts::EMPTY;
    layouts.mixed=active_mixed_arrays;
    if let Some(plan)=binding_plan.as_ref(){
        for (id,&binding) in proof.srv_bindings.iter().enumerate(){
            if binding==0 || proof.srv_used[id]==0{continue;}
            let index=binding as usize-1;let p=plan.bindings[index];
            if p.kind!=BINDING_IMAGE_ARRAY{continue;}
            let first=proof.srv_registers[id]-p.register;
            let texel=proof.srv_formats[id]!=0;
            let record=NativeSrvLayout{binding:(index as u32+if texel{SRV_TEXEL_BINDING_BASE}else if mixed_arrays&(1u64<<index)!=0{SRV_BUFFER_BINDING_BASE}else{0}) as u8,first:first as u8,count:proof.srv_ranges[id] as u8,format:proof.srv_formats[id] as u8,stride:proof.srv_strides[id] as u16,reserved:if texel{SRV_LAYOUT_TEXEL}else{0}};
            if texel{layouts.version=RESOURCE_LAYOUT_VERSION;}
            if !record.valid() || layouts.count as usize==SRV_LAYOUT_LIMIT{return UNSUPPORTED;}
            for prior in &layouts.ranges[..layouts.count as usize]{
                if prior.binding%64==record.binding%64 && !prior.compatible_type(record){layouts.mixed|=1u64<<index;}
            }
            layouts.ranges[layouts.count as usize]=record;layouts.count+=1;
        }
    }
    if let Some(plan)=binding_plan.as_ref(){
        for id in 0..32{
            let binding=proof.uav_bindings[id];if binding==0 || proof.uav_used[id]==0 || proof.storage_image_declarations[id]{continue;}
            let index=binding as usize-1;let p=plan.bindings[index];if !matches!(p.kind,BINDING_DESCRIPTOR_UAV|BINDING_UAV_ARRAY){continue;}
            let texel=proof.uav_formats[id]!=0;
            let record=NativeSrvLayout{binding:(index as u32+if texel{UAV_TEXEL_BINDING_BASE}else{0})as u8,first:(proof.uav_registers[id]-p.register)as u8,count:proof.uav_ranges[id]as u8,format:proof.uav_formats[id]as u8,stride:proof.uav_strides[id]as u16,reserved:if texel{UAV_LAYOUT_TEXEL}else{UAV_LAYOUT_RAW}|proof.uav_access[id]};
            if !record.valid() || layouts.count as usize==SRV_LAYOUT_LIMIT{return UNSUPPORTED;}
            for prior in &layouts.ranges[..layouts.count as usize]{if prior.binding%64==record.binding%64 && !prior.compatible_type(record){layouts.mixed|=1u64<<index;}}
            layouts.ranges[layouts.count as usize]=record;layouts.count+=1;layouts.version=RESOURCE_LAYOUT_VERSION;
        }
    }
    for id in 0..32{
        let binding=proof.uav_bindings[id];if binding==0 || !proof.storage_image_declarations[id] || proof.storage_images&(1u64<<(binding-1))==0{continue;}
        let shape=proof.storage_image_shapes[id];let format=match shape>>8{3=>41,1=>42,2=>43,_=>return UNSUPPORTED};
        let index=binding as usize-1;let p=binding_plan.as_ref().unwrap().bindings[index];
        let record=NativeSrvLayout{binding:(binding-1)as u8,first:(proof.uav_registers[id]-p.register)as u8,count:proof.uav_ranges[id]as u8,format,stride:shape,reserved:UAV_LAYOUT_IMAGE|proof.uav_access[id]};
        if !record.valid() || layouts.count as usize==SRV_LAYOUT_LIMIT{return UNSUPPORTED;}
        for prior in &layouts.ranges[..layouts.count as usize]{if prior.binding==record.binding && !prior.compatible_type(record){layouts.mixed|=1u64<<(binding-1);}}
        layouts.ranges[layouts.count as usize]=record;layouts.count+=1;layouts.version=RESOURCE_LAYOUT_VERSION;
    }
    for image in 0..128 {
        let binding=proof.image_bindings[image];
        if binding==0 || proof.image_used[image]==0 || binding_plan.as_ref().unwrap().bindings[binding as usize-1].kind!=BINDING_IMAGE_ARRAY{continue;}
        let p=binding_plan.as_ref().unwrap().bindings[binding as usize-1];
        let record=NativeSrvLayout{binding:(binding-1) as u8,first:(proof.image_registers[image]-p.register) as u8,count:proof.image_ranges[image] as u8,format:0,stride:proof.image_shapes[image] as u16,reserved:SRV_LAYOUT_IMAGE};
        if !record.valid() || layouts.count as usize==SRV_LAYOUT_LIMIT{return UNSUPPORTED;}
        layouts.ranges[layouts.count as usize]=record;layouts.count+=1;layouts.version=RESOURCE_LAYOUT_VERSION;
    }
    for index in 0..64{if layouts.mixed&(1u64<<index)!=0{compiled.buffer_strides[index]=0;compiled.buffer_formats[index]=0;}}
    if let Some(plan)=binding_plan.as_ref(){for (index,p) in plan.bindings[..plan.count as usize].iter().enumerate(){if p.kind==BINDING_IMAGE_ARRAY && proof.storage_srvs&(1u64<<index)==0{compiled.buffer_formats[index]=0;compiled.buffer_strides[index]=0;}}}
    layouts.strides=compiled.buffer_strides;layouts.formats=compiled.buffer_formats;compiled.srv_layouts=layouts;
    let mut sampler_modes=NativeSamplerModes::EMPTY;
    if let Some(plan)=binding_plan.as_ref(){for id in 0..32{
        if !proof.sampler_used[id]{continue;}
        let binding=proof.sampler_bindings[id] as usize-1;
        let first=proof.sampler_registers[id]-plan.bindings[binding].register;
        let count=proof.sampler_ranges[id];
        if count==0 || first+count>16{return UNSUPPORTED;}
        let mask=(((1u32<<count)-1)<<first) as u16;
        if proof.sampler_comparison[id]{sampler_modes.comparison[binding]|=mask;}else{sampler_modes.ordinary[binding]|=mask;}
    }}
    if !sampler_modes.valid(){return UNSUPPORTED;}
    compiled.sampler_modes=sampler_modes;
    let mut translated_bindings = binding_plan;
    if let Some(plan) = translated_bindings.as_mut() {
        for (i, p) in plan.bindings[..plan.count as usize].iter_mut().enumerate() {
            if proof.buffer_formats.0[i] != 0 && p.kind!=BINDING_UAV_ARRAY && (proof.storage_srvs|proof.storage_uavs)&(1u64<<i)!=0 { p.kind=if p.kind==BINDING_DESCRIPTOR_UAV{BINDING_TYPED_UAV}else if p.kind==BINDING_IMAGE_ARRAY{BINDING_TYPED_SRV_ARRAY}else{BINDING_TYPED_SRV}; }
            if mixed_arrays&(1u64<<i)!=0 {p.kind=BINDING_MIXED_SRV_ARRAY;}
            if p.kind == BINDING_DESCRIPTOR_SRV && proof.image_bindings.contains(&(i as u32 + 1)) { p.kind = BINDING_SAMPLED_IMAGE; }
            if p.kind==BINDING_IMAGE_ARRAY && proof.storage_srvs&(1u64<<i)!=0{p.kind=BINDING_STORAGE_SRV_ARRAY;}
            if matches!(p.kind,BINDING_DESCRIPTOR_UAV|BINDING_UAV_ARRAY) && proof.storage_image_declarations.iter().enumerate().any(|(id,&image)|image&&proof.uav_bindings[id]==i as u32+1){p.kind=if p.kind==BINDING_UAV_ARRAY{BINDING_STORAGE_IMAGE_ARRAY}else{BINDING_STORAGE_IMAGE};}
        }
    }
    
    
    let status = unsafe {
        if let Some(mapping)=logical_map {
            if let Some(plan)=stream_output.as_ref(){if owned.stage!=STAGE_GEOMETRY || !plan.valid(&output_signatures){return INVALID;}if plan.needs_component_lowering(){compiled.stream_output=Some((*plan,output_signatures.clone()));}}
            ql_shader_native_translate_mapped(&owned,translated_bindings.as_ref().expect("mapped resources own physical bindings"),mapping.as_ptr(),mapping.len() as u32,stream_output.as_ref().map_or(core::ptr::null(),|p|p),&mut compiled.raw)
        } else if let Some(ref plan)=stream_output {
            if owned.stage!=STAGE_GEOMETRY || !plan.valid(&output_signatures){return INVALID;}
            if plan.needs_component_lowering(){compiled.stream_output=Some((*plan,output_signatures.clone()));}
            ql_shader_native_translate_stream_output(&owned,translated_bindings.as_ref().unwrap(),plan,&mut compiled.raw)
        } else if !io_requirements.is_null() {
            ql_shader_native_translate_stage_io(
                &owned,
                translated_bindings.as_ref().expect("IO owns binding plan"),
                &mut compiled.raw,
            )
        } else if let Some(plan) = translated_bindings.as_ref() {
            ql_shader_native_translate_bindings(&owned, plan, &mut compiled.raw)
        } else {
            match constant_plan.as_ref() {
                Some(plan) => ql_shader_native_translate_constants(&owned, plan, &mut compiled.raw),
                None => ql_shader_native_translate(&owned, &mut compiled.raw),
            }
        }
    };

    if status < 0 {
        return FAIL;
    }
    // Counter descriptors are a distinct physical interface, not an alias of
    // the primary structured data binding. Root UAVs never supply counters.
    if !compiled.raw.code.is_null() && compiled.raw.bytes<=MAX_OUTPUT && compiled.raw.bytes%4==0 {
        let code=unsafe{std::slice::from_raw_parts(compiled.raw.code,compiled.raw.bytes)};
        let Some(slots)=counter_slots(code)else{return UNSUPPORTED;};
        if slots!=0 {
            let Some(plan)=binding_plan.as_ref()else{return UNSUPPORTED;};
            let mut covered=0;
            for (index,p) in plan.bindings[..plan.count as usize].iter().enumerate(){
                if slots&(1u64<<p.offset)==0{continue;}
                if !matches!(p.kind,BINDING_DESCRIPTOR_UAV|BINDING_UAV_ARRAY) || (compiled.buffer_strides[index]==0 && !compiled.srv_layouts.ranges[..compiled.srv_layouts.count as usize].iter().any(|r|usize::from(r.binding)%64==index && r.role()==UAV_LAYOUT_RAW && r.stride!=0)){return UNSUPPORTED;}
                covered|=1u64<<p.offset;compiled.counter_bindings|=1u64<<index;
            }
            if covered!=slots{return UNSUPPORTED;}
            compiled.counter_slots=slots;
        }
    }

    unsafe {
        if binding_plan.is_some() {
            let status = if descriptor_tables {
                let mask = binding_plan.as_ref().unwrap().bindings
                    [..binding_plan.as_ref().unwrap().count as usize]
                    .iter()
                    .filter(|p| matches!(p.kind, BINDING_TABLE_CBV | BINDING_SAMPLED_IMAGE | BINDING_SAMPLER | BINDING_ROOT_UNIFORM | BINDING_DESCRIPTOR_SRV | BINDING_DESCRIPTOR_UAV | BINDING_IMAGE_ARRAY | BINDING_SAMPLER_ARRAY | BINDING_CBV_ARRAY | BINDING_UAV_ARRAY))
                    .fold(0u64, |mask, p| mask | (1u64 << p.offset));
                if general_graphics {
                    super::publish_compiled_general_resources(compiled,request.stage,result_bytes,output,mask)
                } else if proof.vertex_operations {
                    super::publish_compiled_vertex_operations(
                        compiled,
                        request.stage,
                        result_bytes,
                        output,
                        mask,
                    )
                } else if vertex_point_size {
                    super::publish_compiled_vertex_point_size(
                        compiled,
                        request.stage,
                        result_bytes,
                        output,
                        mask,
                    )
                } else if pixel_coverage {
                    super::publish_compiled_pixel_coverage(
                        compiled,
                        request.stage,
                        result_bytes,
                        output,
                        mask,
                    )
                } else if proof.pixel_derivatives {
                    super::publish_compiled_pixel_derivatives(
                        compiled,
                        request.stage,
                        result_bytes,
                        output,
                        mask,
                    )
                } else {
                    super::publish_compiled_tables(
                        compiled,
                        request.stage,
                        result_bytes,
                        output,
                        mask,
                    )
                }
            } else {
                super::publish_compiled_bindings(compiled, request.stage, result_bytes, output)
            };
            if status >= 0 {
                requirements.write(proof.requirements);
                if !io_requirements.is_null() {
                    let mut io = NativeIoRequirements {
                        version: IO_VERSION,
                        bytes: core::mem::size_of::<NativeIoRequirements>() as u32,
                        resource_bytes: proof.requirements.resource_bytes,
                        ..NativeIoRequirements::default()
                    };
                    for signature in &input {
                        if matches!(request.stage,STAGE_GEOMETRY|STAGE_HULL|STAGE_DOMAIN) && signature.system_value==SYSTEM_PRIMITIVE_ID {continue;}
                        let register = signature.register as usize;
                        let used = if request.stage==STAGE_HULL && !proof.explicit_hull_outputs{signature.mask}else{proof.read_inputs[register]};
                        if distance_system(signature.system_value){distance_io(&mut io.inputs[register],signature,used);continue;}
                        if used != 0 {
                            add_native_io(&mut io.inputs[register],signature.system_value,signature.mask,signature.component_type,used);
                        }
                    }
                    for signature in &output_signatures {
                        if general_graphics && request.stage==STAGE_PIXEL && implicit_pixel_output(signature){continue;}
                        let register = signature.register as usize;
                        let written = if request.stage==STAGE_HULL && !proof.explicit_hull_outputs{signature.mask}else{proof.written_outputs[register]};
                        if distance_system(signature.system_value){distance_io(&mut io.outputs[register],signature,written);continue;}
                        if written != 0 {
                            add_native_io(&mut io.outputs[register],signature.system_value,signature.mask,signature.component_type,written);
                        }
                    }
                    io.tessellation=proof.tessellation;
                    io.patch_count=patches.len() as u32;io.patches[..patches.len()].copy_from_slice(&patches);
                    io_requirements.write(io);
                }
            }
            status
        } else if constant_plan.is_some() {
            publish_compiled_constants(compiled, request.stage, result_bytes, output, true)
        } else {
            publish_compiled(compiled, request.stage, result_bytes, output)
        }
    }
}

/// Genuine upstream declaration observations must be covered by actual R0 data.
/// General IO, arrays/relative registers and compute input declarations
/// are outside this subset. PS admits only authoritative unnamed color register o0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_admit_declaration(
    request: *const NativeRequest,
    context: *mut core::ffi::c_void,
    operation: u32,
    register: u32,
    mask: u32,
    system_value: u32,
    observations: u32,
) -> i32 {
    let request = unsafe { &*request };
    let stage_io = unsafe { &*context.cast::<NativeProof>() }.stage_io;

    if observations != 0 || !matches!(request.stage, STAGE_VERTEX | STAGE_PIXEL | STAGE_GEOMETRY) {
        return 0;
    }
    if !stage_io
        && request.stage == STAGE_PIXEL
        && (operation != VKD3DSIH_DCL_OUTPUT || system_value != SYSTEM_NONE)
    {
        return 0;
    }
    let (pointer, count) = match operation {
        VKD3DSIH_DCL_INPUT_PS | VKD3DSIH_DCL_INPUT_PS_SIV
            if stage_io && request.stage == STAGE_PIXEL =>
        {
            (request.inputs, request.input_count)
        }
        VKD3DSIH_DCL_OUTPUT
            if stage_io && matches!(request.stage,STAGE_VERTEX|STAGE_GEOMETRY) && system_value == SYSTEM_NONE =>
        {
            (request.outputs, request.output_count)
        }
        VKD3DSIH_DCL_OUTPUT if request.stage == STAGE_PIXEL => {
            (request.outputs, request.output_count)
        }
        VKD3DSIH_DCL_INPUT if matches!(request.stage,STAGE_VERTEX|STAGE_GEOMETRY) && system_value == SYSTEM_NONE => {
            (request.inputs, request.input_count)
        }
        VKD3DSIH_DCL_INPUT_SGV | VKD3DSIH_DCL_INPUT_SIV => (request.inputs, request.input_count),
        VKD3DSIH_DCL_OUTPUT_SGV | VKD3DSIH_DCL_OUTPUT_SIV => {
            (request.outputs, request.output_count)
        }
        _ => return 0,
    };
    let signatures = unsafe { core::slice::from_raw_parts(pointer, count as usize) };
    let input_operation=matches!(operation,VKD3DSIH_DCL_INPUT|VKD3DSIH_DCL_INPUT_SGV|VKD3DSIH_DCL_INPUT_SIV|VKD3DSIH_DCL_INPUT_PS|VKD3DSIH_DCL_INPUT_PS_SIV);
    let distance_alias=system_value==SYSTEM_NONE && if input_operation{request.stage!=STAGE_VERTEX}else{request.stage!=STAGE_PIXEL};
    let distance_mask=signatures.iter().filter(|p|p.register==register && distance_system(p.system_value)).fold(0,|m,p|m|p.mask);
    if register >= REGISTER_LIMIT
        || mask==0 || mask & !signatures.iter().filter(|entry|entry.register==register && (entry.system_value==system_value || (distance_alias && distance_system(entry.system_value)))).fold(0,|m,p|m|p.mask)!=0
    {
        return 0;
    }

    let proof = unsafe { &mut *context.cast::<NativeProof>() };
    let declared = if matches!(
        operation,
        VKD3DSIH_DCL_INPUT
            | VKD3DSIH_DCL_INPUT_SGV
            | VKD3DSIH_DCL_INPUT_SIV
            | VKD3DSIH_DCL_INPUT_PS
            | VKD3DSIH_DCL_INPUT_PS_SIV
    ) {
        &mut proof.inputs
    } else {
        &mut proof.outputs
    };

    let packed=stage_io && if input_operation {request.stage!=STAGE_VERTEX} else {request.stage!=STAGE_PIXEL};
    if declared[register as usize] != 0 && !((packed || distance_system(system_value) || (distance_alias && mask&!distance_mask==0)) && declared[register as usize]&mask==0) {
        return i32::from(proof.geometry_stream_output && request.stage==STAGE_GEOMETRY && declared[register as usize]==mask);
    }

    declared[register as usize] |= mask;
    1
}

/// Componentwise admitted operations may consume only declared signature lanes.
/// C reports genuine decoded swizzle/write masks; Rust owns the range proof.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_observe_use(
    context: *mut core::ffi::c_void,
    role: u32,
    register: u32,
    swizzle: u32,
    destination_mask: u32,
    observations: u32,
) -> i32 {
    if observations != 0
        || register >= REGISTER_LIMIT
        || destination_mask == 0
        || destination_mask & !MASK_VECTOR4 != 0
    {
        return 0;
    }

    let proof = unsafe { &mut *context.cast::<NativeProof>() };
    let (declared, used) = match role {
        USE_INPUT_READ => {
            let mut used = 0;

            for component in 0..VECTOR_COMPONENTS {
                if destination_mask & (1 << component) != 0 {
                    used |= 1
                        << ((swizzle >> (component * SWIZZLE_COMPONENT_BITS))
                            & SWIZZLE_COMPONENT_MASK);
                }
            }

            (proof.inputs[register as usize], used)
        }
        USE_OUTPUT_WRITE => (proof.outputs[register as usize], destination_mask),
        _ => return 0,
    };

    if used == 0 || used & !declared != 0 {
        return 0;
    }

    if role == USE_OUTPUT_WRITE {
        proof.written_outputs[register as usize] |= used;
    } else if role == USE_INPUT_READ {
        proof.read_inputs[register as usize] |= used;
    }

    1
}

/// Require one genuine decoded declaration before publishing native compute code.
/// Shader Model 5 allows 1,024 threads per group and at most 64 in Z.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_admit_compute_group(
    context: *mut core::ffi::c_void,
    stage: u32,
    x: u32,
    y: u32,
    z: u32,
) -> i32 {
    let proof = unsafe { &mut *context.cast::<NativeProof>() };

    if stage != STAGE_COMPUTE
        || proof.compute_group_declared
        || x == 0 || x > 1024 || y == 0 || y > 1024 || z == 0 || z > 64
        || x * y * z > 1024
    {
        return 0;
    }

    proof.compute_group_declared = true;
    1
}

// Strict constant PS sequencing makes the full-write proof definite: exactly
// one declared output, one unconditional immediate float4 MOV, then one RET.
// There is no accepted branch, early return, conditional write or output read.
const PIXEL_START: u32 = 0;
const PIXEL_DECLARED: u32 = 1;
const PIXEL_WRITTEN: u32 = 2;
const PIXEL_FINISHED: u32 = 3;

/// The C shape inspector queries only this immutable opt-in proof bit.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_vertex_operations(
    context: *const core::ffi::c_void,
) -> i32 {
    i32::from(!context.is_null() && unsafe { &*context.cast::<NativeProof>() }.vertex_operations)
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_pixel_arithmetic(
    context: *const core::ffi::c_void,
) -> i32 {
    if context.is_null() {
        return 0;
    }
    let proof = unsafe { &*context.cast::<NativeProof>() };
    if proof.pixel_saturation {
        3
    } else if proof.pixel_math {
        2
    } else {
        i32::from(proof.pixel_arithmetic)
    }
}

// Integer ALU operations for the native flow-capable stages. Older pixel and vertex
// compiler entries keep their previous operation restrictions.
#[unsafe(no_mangle)]
pub extern "C" fn ql_shader_native_integer_operation(
    operation: u32,
    observations: u32,
) -> i32 {
    i32::from(
        observations == 0
            && matches!(
                operation,
                VKD3DSIH_IEQ
                    | VKD3DSIH_INE
                    | VKD3DSIH_ILT
                    | VKD3DSIH_IGE
                    | VKD3DSIH_ULT
                    | VKD3DSIH_UGE
                    | VKD3DSIH_ISHR
                    | VKD3DSIH_IMIN
                    | VKD3DSIH_IMAX
                    | VKD3DSIH_UMIN
                    | VKD3DSIH_UMAX
                    | VKD3DSIH_INEG
                    | VKD3DSIH_NOT
                    | VKD3DSIH_IMAD
                    | VKD3DSIH_UMAD
                    | VKD3DSIH_BFI
                    | VKD3DSIH_UBFE
                    | VKD3DSIH_IBFE
                    | VKD3DSIH_BFREV
                    | VKD3DSIH_COUNTBITS
                    | VKD3DSIH_FIRSTBIT_HI
                    | VKD3DSIH_FIRSTBIT_SHI
                    | VKD3DSIH_FIRSTBIT_LO
            ),
    )
}
/// Additional operations are admitted only by the opt-in pixel-math inspector;
/// the frozen shared/base shader admission policy is unchanged.
#[unsafe(no_mangle)]
pub extern "C" fn ql_shader_native_pixel_math_operation(operation: u32, observations: u32) -> i32 {
    i32::from(
        observations == 0
            && matches!(
                operation,
                VKD3DSIH_DSX
                    | VKD3DSIH_DSX_FINE
                    | VKD3DSIH_DSX_COARSE
                    | VKD3DSIH_DSY
                    | VKD3DSIH_DSY_FINE
                    | VKD3DSIH_DSY_COARSE
                    | VKD3DSIH_DP2
                    | VKD3DSIH_DP3
                    | VKD3DSIH_DP4
                    | VKD3DSIH_MIN
                    | VKD3DSIH_MAX
                    | VKD3DSIH_DIV
                    | VKD3DSIH_RCP
                    | VKD3DSIH_RSQ
                    | VKD3DSIH_SQRT
                    | VKD3DSIH_FRC
                    | VKD3DSIH_EXP
                    | VKD3DSIH_LOG
                    | VKD3DSIH_ROUND_NE
                    | VKD3DSIH_ROUND_NI
                    | VKD3DSIH_ROUND_PI
                    | VKD3DSIH_ROUND_Z
                    | VKD3DSIH_LT
                    | VKD3DSIH_GE
                    | VKD3DSIH_EQ
                    | VKD3DSIH_NE
                    | VKD3DSIH_MOVC
            ),
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_pixel_control_flow(
    context: *const core::ffi::c_void,
) -> i32 {
    i32::from(!context.is_null() && unsafe { &*context.cast::<NativeProof>() }.pixel_control_flow)
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_pixel_multi_output(
    context: *const core::ffi::c_void,
) -> i32 {
    i32::from(!context.is_null() && unsafe { &*context.cast::<NativeProof>() }.pixel_multi_output)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_pixel_derivatives(
    context: *const core::ffi::c_void,
) -> i32 {
    i32::from(!context.is_null() && unsafe { &*context.cast::<NativeProof>() }.pixel_derivatives)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_pixel_source_modifiers(
    context: *const core::ffi::c_void,
) -> i32 {
    i32::from(
        !context.is_null() && unsafe { &*context.cast::<NativeProof>() }.pixel_source_modifiers,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_pixel_dot_products(
    context: *const core::ffi::c_void,
) -> i32 {
    i32::from(!context.is_null() && unsafe { &*context.cast::<NativeProof>() }.pixel_dot_products)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_stage_io(context: *const core::ffi::c_void) -> i32 {
    i32::from(!context.is_null() && unsafe { &*context.cast::<NativeProof>() }.stage_io)
}

/// C reports only genuine decoded instruction shape/operand observations. Rust
/// owns the ordered admission; no compiler opcode or successful output is made up.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_admit_pixel_instruction(
    context: *mut core::ffi::c_void,
    operation: u32,
    observations: u32,
) -> i32 {
    let proof = unsafe { &mut *context.cast::<NativeProof>() };
    if observations != 0 {
        return 0;
    }
    if proof.vertex_operations {
        if matches!(
            operation,
            VKD3DSIH_DCL_INPUT | VKD3DSIH_DCL_INPUT_SGV | VKD3DSIH_DCL_INPUT_SIV
        ) {
            return i32::from(matches!(proof.pixel_phase, PIXEL_START | PIXEL_DECLARED));
        }
        if matches!(
            operation,
            VKD3DSIH_DCL_OUTPUT | VKD3DSIH_DCL_OUTPUT_SGV | VKD3DSIH_DCL_OUTPUT_SIV
        ) {
            if !matches!(proof.pixel_phase, PIXEL_START | PIXEL_DECLARED) {
                return 0;
            }
            proof.pixel_phase = PIXEL_DECLARED;
            return 1;
        }
        if matches!(
            operation,
            VKD3DSIH_DCL_CONSTANT_BUFFER
                | VKD3DSIH_DCL_RESOURCE_RAW
                | VKD3DSIH_DCL_RESOURCE_STRUCTURED
        ) {
            return i32::from(matches!(proof.pixel_phase, PIXEL_START | PIXEL_DECLARED));
        }
    }
    if proof.sampled && matches!(operation, VKD3DSIH_DCL | VKD3DSIH_DCL_SAMPLER) {
        return i32::from(matches!(proof.pixel_phase, PIXEL_START | PIXEL_DECLARED));
    }
    if proof.sampled && matches!(operation, VKD3DSIH_RESINFO | VKD3DSIH_LD | VKD3DSIH_SAMPLE | VKD3DSIH_SAMPLE_LOD | VKD3DSIH_SAMPLE_B | VKD3DSIH_SAMPLE_GRAD | VKD3DSIH_LOD) {
        if operation==VKD3DSIH_LOD && proof.stage!=STAGE_PIXEL{return 0;}
        if !matches!(proof.pixel_phase, PIXEL_DECLARED | PIXEL_WRITTEN) { return 0; }
        proof.pixel_phase = PIXEL_WRITTEN;
        return 1;
    }
    if proof.pixel_control_flow && operation == VKD3DSIH_DISCARD {
        return i32::from(proof.stage == STAGE_PIXEL
            && matches!(proof.pixel_phase, PIXEL_DECLARED | PIXEL_WRITTEN));
    }
    if proof.pixel_control_flow && matches!(operation, VKD3DSIH_IF | VKD3DSIH_ELSE | VKD3DSIH_ENDIF)
    {
        if !matches!(proof.pixel_phase, PIXEL_DECLARED | PIXEL_WRITTEN) {
            return 0;
        }
        match operation {
            VKD3DSIH_IF => {
                if proof.flow_depth == PIXEL_FLOW_LIMIT {
                    return 0;
                }
                proof.flow_frames[proof.flow_depth] = PixelFlowFrame {
                    entry: proof.written_outputs,
                    ..PixelFlowFrame::default()
                };
                proof.flow_depth += 1;
            }
            VKD3DSIH_ELSE => {
                if proof.flow_depth == 0 {
                    return 0;
                }
                let frame = &mut proof.flow_frames[proof.flow_depth - 1];
                if frame.has_else {
                    return 0;
                }
                frame.then_outputs = proof.written_outputs;
                frame.has_else = true;
                proof.written_outputs = frame.entry;
            }
            VKD3DSIH_ENDIF => {
                if proof.flow_depth == 0 {
                    return 0;
                }
                proof.flow_depth -= 1;
                let frame = proof.flow_frames[proof.flow_depth];
                let other = if frame.has_else {
                    frame.then_outputs
                } else {
                    frame.entry
                };
                for i in 0..REGISTER_LIMIT as usize {
                    proof.written_outputs[i] &= other[i];
                }
            }
            _ => unreachable!(),
        }
        proof.pixel_phase = PIXEL_WRITTEN;
        return 1;
    }
    if proof.pixel_control_flow && operation == VKD3DSIH_RET && proof.flow_depth != 0 {
        return 0;
    }
    if proof.pixel_control_flow
        && ql_shader_native_integer_operation(operation, observations) != 0
    {
        if !matches!(proof.pixel_phase, PIXEL_DECLARED | PIXEL_WRITTEN) {
            return 0;
        }
        proof.pixel_phase = PIXEL_WRITTEN;
        return 1;
    }
    if proof.pixel_arithmetic {
        if proof.stage_io && matches!(operation, VKD3DSIH_DCL_INPUT_PS | VKD3DSIH_DCL_INPUT_PS_SIV)
        {
            return i32::from(matches!(proof.pixel_phase, PIXEL_START | PIXEL_DECLARED));
        }
        if proof.pixel_math && ql_shader_native_pixel_math_operation(operation, observations) != 0 {
            if !matches!(proof.pixel_phase, PIXEL_DECLARED | PIXEL_WRITTEN) {
                return 0;
            }
            proof.pixel_phase = PIXEL_WRITTEN;
            return 1;
        }
        match (proof.pixel_phase, operation) {
            (PIXEL_START, VKD3DSIH_DCL_GLOBAL_FLAGS) if !proof.pixel_flags_declared => {
                proof.pixel_flags_declared = true
            }
            (
                PIXEL_START,
                VKD3DSIH_DCL_CONSTANT_BUFFER
                | VKD3DSIH_DCL_RESOURCE_RAW
                | VKD3DSIH_DCL_RESOURCE_STRUCTURED,
            ) => {}
            (PIXEL_START | PIXEL_DECLARED, VKD3DSIH_DCL_OUTPUT)
                if proof.pixel_multi_output || proof.pixel_phase == PIXEL_START =>
            {
                proof.pixel_phase = PIXEL_DECLARED
            }
            (PIXEL_START | PIXEL_DECLARED, VKD3DSIH_DCL_TEMPS) if !proof.pixel_temps_declared => {
                proof.pixel_temps_declared = true
            }
            (
                PIXEL_DECLARED | PIXEL_WRITTEN,
                VKD3DSIH_MOV
                | VKD3DSIH_ADD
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
                | VKD3DSIH_LD_RAW
                | VKD3DSIH_LD_STRUCTURED,
            ) => proof.pixel_phase = PIXEL_WRITTEN,
            (PIXEL_WRITTEN, VKD3DSIH_RET) => proof.pixel_phase = PIXEL_FINISHED,
            _ => return 0,
        }
        return 1;
    }
    match (proof.pixel_phase, operation) {
        (PIXEL_START, VKD3DSIH_DCL_GLOBAL_FLAGS) if !proof.pixel_flags_declared => {
            proof.pixel_flags_declared = true;
        }
        (PIXEL_START, VKD3DSIH_DCL_CONSTANT_BUFFER)
            if proof.constant_plan.is_some() || proof.binding_plan.is_some() => {}
        (PIXEL_START, VKD3DSIH_DCL_RESOURCE_RAW)
            if proof.binding_plan.as_ref().is_some_and(|p| {
                p.bindings[..p.count as usize]
                    .iter()
                    .any(|b| b.kind == BINDING_SRV)
            }) => {}
        (PIXEL_START, VKD3DSIH_DCL_RESOURCE_STRUCTURED) if proof.structured => {}
        (PIXEL_START, VKD3DSIH_DCL_OUTPUT) => proof.pixel_phase = PIXEL_DECLARED,
        (PIXEL_DECLARED, VKD3DSIH_LD_RAW) if proof.binding_plan.is_some() => {
            proof.pixel_phase = PIXEL_WRITTEN
        }
        (PIXEL_DECLARED, VKD3DSIH_LD_STRUCTURED) if proof.structured => {
            proof.pixel_phase = PIXEL_WRITTEN
        }
        (PIXEL_DECLARED, VKD3DSIH_MOV) => proof.pixel_phase = PIXEL_WRITTEN,
        (PIXEL_WRITTEN, VKD3DSIH_RET) => proof.pixel_phase = PIXEL_FINISHED,
        _ => return 0,
    }
    1
}

/// Additive native-policy features. Older ABI2 clients retain the same record
/// layout and outputs; a loader must query this before requesting a new feature.
#[unsafe(no_mangle)]
pub extern "C" fn QemuLightningShaderNativeGetFeatures() -> u32 {
    FEATURE_STREAM_OUTPUT | FEATURE_VERTEX_LAYER
        | FEATURE_VERTEX_INPUT
        | FEATURE_ROOT_CONSTANTS
        | FEATURE_ROOT_CBV
        | FEATURE_ROOT_SRV
        | FEATURE_ROOT_UAV
        | FEATURE_STRUCTURED_BUFFERS
        | FEATURE_DESCRIPTOR_TABLES
        | FEATURE_PIXEL_ARITHMETIC
        | FEATURE_PIXEL_MATH
        | FEATURE_PIXEL_SATURATION
        | FEATURE_STAGE_IO
        | FEATURE_PIXEL_DOT_PRODUCTS
        | FEATURE_PIXEL_SOURCE_MODIFIERS
        | FEATURE_PIXEL_DERIVATIVES
        | FEATURE_PIXEL_MULTI_OUTPUT
        | FEATURE_PIXEL_CONTROL_FLOW
        | FEATURE_PIXEL_COVERAGE_GUARD
        | FEATURE_VERTEX_POINT_SIZE
        | FEATURE_VERTEX_OPERATIONS
        | FEATURE_VERTEX_CONTROL_FLOW
        | FEATURE_SAMPLED_TEXTURES
        | FEATURE_DRIVER_RESOURCES
        | FEATURE_ROOT_UNIFORMS
        | FEATURE_TEXEL_LOADS
        | FEATURE_IMAGE_DIMENSIONS
        | FEATURE_STORAGE_SRVS
        | FEATURE_DRIVER_COMPUTE
        | FEATURE_TYPED_BUFFERS
        | FEATURE_GRAPHICS_RESOURCES
        | FEATURE_COMPUTE_IMAGES
}

/// Only a declared, unambiguous matching root-constant buffer can supply words.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_constant_declaration(
    context: *mut core::ffi::c_void,
    id: u32,
    register: u32,
    space: u32,
    vectors: u32,
    observations: u32,
) -> i32 {
    unsafe{ql_shader_native_constant_range_declaration(context,id,register,space,register,vectors,observations)}
}
fn finite_declaration_last(p:NativeResourceBinding,register:u32,last:u32)->Option<u32>{
    let array=matches!(p.kind,BINDING_CBV_ARRAY|BINDING_IMAGE_ARRAY|BINDING_SAMPLER_ARRAY|BINDING_UAV_ARRAY);
    let end=p.register.checked_add(if array{p.words.checked_sub(1)?}else{0})?;
    if register<p.register || register>end || last<register{return None;}
    if last==u32::MAX && array{Some(end)}else{(last<=end).then_some(last)}
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_constant_range_declaration(context:*mut core::ffi::c_void,id:u32,register:u32,space:u32,last:u32,vectors:u32,observations:u32)->i32 {
    if last<register{return 0;}
    if context.is_null() || id >= 32 || observations & !2 != 0 || vectors == 0 || vectors > 4096 {
        return 0;
    }
    let proof = unsafe { &mut *context.cast::<NativeProof>() };
    let visibility = match proof.stage {
        STAGE_VERTEX => 1,
        STAGE_PIXEL => 5,
        STAGE_COMPUTE => 0,
        STAGE_GEOMETRY => 4,
        STAGE_HULL=>2,
        STAGE_DOMAIN=>3,
        _ => return 0,
    };
    let (index, limit) = if let Some(plan) = proof.binding_plan.as_ref() {
        let Some(index) = plan.bindings[..plan.count as usize].iter().position(|p| {
            matches!(p.kind, BINDING_CONSTANTS | BINDING_CBV | BINDING_TABLE_CBV | BINDING_ROOT_UNIFORM | BINDING_CBV_ARRAY)
                && finite_declaration_last(*p,register,last).is_some()
                && p.space == space
                && (p.visibility == 0 || (visibility != 0 && p.visibility == visibility))
        }) else {
            return 0;
        };
        let p = plan.bindings[index];
        if observations != 0 && (!proof.indexed_uniforms || !matches!(p.kind, BINDING_TABLE_CBV | BINDING_ROOT_UNIFORM | BINDING_CBV_ARRAY)) { return 0; }
        (
            index,
            if matches!(p.kind, BINDING_CBV | BINDING_TABLE_CBV | BINDING_ROOT_UNIFORM | BINDING_CBV_ARRAY) {
                4096
            } else {
                (p.words + 3) / 4
            },
        )
    } else if let Some(plan) = proof.constant_plan.as_ref() {
        if observations != 0 { return 0; }
        let Some(index) = plan.bindings[..plan.count as usize].iter().position(|p| {
            p.register == register
                && p.space == space
                && (p.visibility == 0 || (visibility != 0 && p.visibility == visibility))
        }) else {
            return 0;
        };
        (index, (plan.bindings[index].words + 3) / 4)
    } else {
        return 0;
    };
    if proof.constant_bindings[id as usize] != 0 || vectors > limit {
        return 0;
    }
    proof.constant_bindings[id as usize] = index as u32 + 1;
    proof.constant_registers[id as usize] = register;
    proof.constant_vectors[id as usize] = vectors;
    let last=proof.binding_plan.as_ref().map_or(last,|p|finite_declaration_last(p.bindings[index],register,last).expect("selected finite constant range"));
    proof.constant_ranges[id as usize]=last-register+1;
    proof.dynamic_constants[id as usize] = observations != 0;
    1
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_constant_read(
    context: *mut core::ffi::c_void,
    id: u32,
    register: u32,
    vector: u32,
    swizzle: u32,
    mask: u32,
    observations: u32,
) -> i32 {
    if context.is_null()
        || id >= 32
        || observations != 0
        || mask == 0
        || mask & !15 != 0
        || swizzle & !255 != 0
    {
        return 0;
    }
    let proof = unsafe { &mut *context.cast::<NativeProof>() };
    let index = proof.constant_bindings[id as usize];
    if index == 0
        || !register.checked_sub(proof.constant_registers[id as usize]).is_some_and(|r|r<proof.constant_ranges[id as usize].max(1))
        || vector >= proof.constant_vectors[id as usize]
    {
        return 0;
    }
    let (words, resource) = if let Some(plan) = proof.binding_plan.as_ref() {
        let p = plan.bindings[index as usize - 1];
        if matches!(p.kind,BINDING_ROOT_UNIFORM|BINDING_CBV_ARRAY) { proof.root_uniforms |= 1u64 << (index - 1); }
        if matches!(p.kind, BINDING_CBV | BINDING_TABLE_CBV | BINDING_ROOT_UNIFORM | BINDING_CBV_ARRAY) {
            (65536 / 4, true)
        } else {
            (p.words, false)
        }
    } else if let Some(plan) = proof.constant_plan.as_ref() {
        (plan.bindings[index as usize - 1].words, false)
    } else {
        return 0;
    };
    let mut end = 0;
    for component in 0..4 {
        if mask & (1 << component) != 0 {
            let word = vector * 4 + ((swizzle >> (component * 2)) & 3);
            if word >= words {
                return 0;
            }
            end = end.max((word + 1) * 4);
        }
    }
    if resource {
        let bytes = &mut proof.requirements.resource_bytes[index as usize - 1];
        *bytes = (*bytes).max(end);
    }
    1
}

/// Relative vector indices are legal only for descriptor-backed uniforms.
/// Vulkan robustBufferAccess2 governs the actual descriptor range at execution.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_constant_read_indexed(context: *mut core::ffi::c_void,id: u32,register: u32,swizzle: u32,mask: u32,observations: u32) -> i32 {
    if context.is_null() || id >= 32 || observations != 0 || mask == 0 || mask & !15 != 0 || swizzle & !255 != 0 { return 0; }
    let proof = unsafe { &mut *context.cast::<NativeProof>() };
    let index = proof.constant_bindings[id as usize];
    if !proof.indexed_uniforms || !proof.dynamic_constants[id as usize] || index == 0 || !register.checked_sub(proof.constant_registers[id as usize]).is_some_and(|r|r<proof.constant_ranges[id as usize].max(1)) { return 0; }
    let Some(plan) = proof.binding_plan.as_ref() else { return 0; };
    let kind = plan.bindings[index as usize - 1].kind;
    if !matches!(kind, BINDING_TABLE_CBV | BINDING_ROOT_UNIFORM | BINDING_CBV_ARRAY) { return 0; }
    if matches!(kind,BINDING_ROOT_UNIFORM|BINDING_CBV_ARRAY) { proof.root_uniforms |= 1u64 << (index - 1); }
    let bytes = &mut proof.requirements.resource_bytes[index as usize - 1];
    // A root descriptor is bounded by the retained allocation tail, not by the
    // shader declaration. Preserve any larger static BDA prefix from the other stage.
    *bytes = (*bytes).max(if kind == BINDING_ROOT_UNIFORM { 4 } else { proof.constant_vectors[id as usize] * 16 });
    1
}

/// Prove a non-array raw SRV declaration against its own t-register namespace.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_srv_declaration(
    context: *mut core::ffi::c_void,
    id: u32,
    register: u32,
    space: u32,
    observations: u32,
) -> i32 {
    if context.is_null() || id >= 128 || observations != 0 {
        return 0;
    }
    let proof = unsafe { &mut *context.cast::<NativeProof>() };
    let visibility = match proof.stage {
        STAGE_VERTEX => 1,
        STAGE_PIXEL => 5,
        STAGE_COMPUTE => 0,
        STAGE_GEOMETRY => 4,
        STAGE_HULL=>2,
        STAGE_DOMAIN=>3,
        _ => return 0,
    };
    let Some(plan) = proof.binding_plan.as_ref() else {
        return 0;
    };
    let Some(index) = plan.bindings[..plan.count as usize].iter().position(|p| {
        matches!(p.kind, BINDING_SRV | BINDING_DESCRIPTOR_SRV | BINDING_IMAGE_ARRAY)
            && p.register <= register
            && p.register.checked_add(if p.kind==BINDING_IMAGE_ARRAY{p.words-1}else{0}).is_some_and(|last|register<=last)
            && p.space == space
            && (p.visibility == 0 || (visibility != 0 && p.visibility == visibility))
    }) else {
        return 0;
    };
    if proof.srv_bindings[id as usize] != 0 || (plan.bindings[index].kind!=BINDING_IMAGE_ARRAY && proof.image_bindings.contains(&(index as u32 + 1))) {
        return 0;
    }
    proof.srv_bindings[id as usize] = index as u32 + 1;
    proof.srv_registers[id as usize] = register;
    proof.srv_ranges[id as usize]=1;
    1
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_srv_range(context:*mut core::ffi::c_void,id:u32,last:u32)->i32{
    if context.is_null() || id>=128{return 0;}
    let proof=unsafe{&mut *context.cast::<NativeProof>()};let binding=proof.srv_bindings[id as usize];if binding==0{return 0;}
    let register=proof.srv_registers[id as usize];let Some(plan)=proof.binding_plan.as_ref()else{return 0;};let p=plan.bindings[binding as usize-1];
    let Some(last)=finite_declaration_last(p,register,last)else{return 0;};
    proof.srv_ranges[id as usize]=last-register+1;1
}
/// Static DWORD-addressed loads are bounded by the retained logical view, never
/// by a guessed allocation size. Dynamic/array addressing remains unsupported.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_srv_read(
    context: *mut core::ffi::c_void,
    id: u32,
    register: u32,
    offset: u32,
    swizzle: u32,
    mask: u32,
    observations: u32,
) -> i32 {
    if context.is_null()
        || id >= 128
        || observations != 0
        || offset % 4 != 0
        || offset >= 65536
        || mask == 0
        || mask & !15 != 0
    {
        return 0;
    }
    let proof = unsafe { &mut *context.cast::<NativeProof>() };
    let index = proof.srv_bindings[id as usize];
    if index == 0 || proof.srv_registers[id as usize] != register {
        return 0;
    }
    let mut end = 0u32;
    for c in 0..4 {
        if mask & (1 << c) != 0 {
            let byte = offset + 4 * ((swizzle >> (2 * c)) & 3);
            if byte > 65532 {
                return 0;
            }
            end = end.max(byte + 4);
        }
    }
    let bytes = &mut proof.requirements.resource_bytes[index as usize - 1];
    *bytes = (*bytes).max(end);
    1
}

/// Only the new storage-binding protocol admits bounded raw compute UAVs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_uav_declaration(
    context: *mut core::ffi::c_void,
    id: u32,
    register: u32,
    space: u32,
    observations: u32,
) -> i32 {
    if context.is_null() || id >= 32 || observations != 0 {
        return 0;
    }
    let proof = unsafe { &mut *context.cast::<NativeProof>() };
    if proof.stage != STAGE_COMPUTE && !proof.general_graphics {
        return 0;
    }
    let Some(plan) = proof.binding_plan.as_ref() else {
        return 0;
    };
    let Some(index) = plan.bindings[..plan.count as usize].iter().position(|p| {
        (p.kind == BINDING_UAV || ((proof.compute_resources || proof.general_graphics) && matches!(p.kind,BINDING_DESCRIPTOR_UAV|BINDING_UAV_ARRAY))) && p.register<=register && p.register.checked_add(if p.kind==BINDING_UAV_ARRAY{p.words-1}else{0}).is_some_and(|end|register<=end) && p.space == space && (p.visibility == 0 || (proof.stage == STAGE_VERTEX && p.visibility == 1) || (proof.stage == STAGE_PIXEL && p.visibility == 5) || (proof.stage==STAGE_GEOMETRY && p.visibility==4) || (proof.stage==STAGE_HULL && p.visibility==2) || (proof.stage==STAGE_DOMAIN && p.visibility==3))
    }) else {
        return 0;
    };
    if proof.uav_bindings[id as usize] != 0 {
        return 0;
    }
    proof.uav_bindings[id as usize] = index as u32 + 1;
    proof.uav_registers[id as usize] = register;
    proof.uav_ranges[id as usize]=1;
    1
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_uav_range(context:*mut core::ffi::c_void,id:u32,last:u32)->i32{
    if context.is_null() || id>=32{return 0;}
    let proof=unsafe{&mut *context.cast::<NativeProof>()};let binding=proof.uav_bindings[id as usize];if binding==0{return 0;}
    let register=proof.uav_registers[id as usize];let Some(plan)=proof.binding_plan.as_ref()else{return 0;};let p=plan.bindings[binding as usize-1];
    let Some(last)=finite_declaration_last(p,register,last)else{return 0;};
    proof.uav_ranges[id as usize]=last-register+1;1
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_counter_access(context:*const core::ffi::c_void,id:u32)->i32{
    if context.is_null() || id>=32{return 0;}let proof=unsafe{&*context.cast::<NativeProof>()};let binding=proof.uav_bindings[id as usize];
    i32::from(binding!=0 && proof.uav_strides[id as usize]!=0 && proof.binding_plan.as_ref().is_some_and(|p|matches!(p.bindings[binding as usize-1].kind,BINDING_DESCRIPTOR_UAV|BINDING_UAV_ARRAY)))
}
/// Access requirements mean read spans for CBV/SRV and write spans for this
/// store-only UAV subset. The root parameter kind preserves the distinction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_uav_store(
    context: *mut core::ffi::c_void,
    id: u32,
    register: u32,
    offset: u32,
    mask: u32,
    observations: u32,
) -> i32 {
    if context.is_null()
        || id >= 32
        || observations != 0
        || offset % 4 != 0
        || offset >= 65536
        || !matches!(mask, 1 | 3 | 7 | 15)
    {
        return 0;
    }
    let proof = unsafe { &mut *context.cast::<NativeProof>() };
    if proof.stage != STAGE_COMPUTE {
        return 0;
    }
    let index = proof.uav_bindings[id as usize];
    if index == 0 || proof.uav_registers[id as usize] != register {
        return 0;
    }
    let end = offset + 4 * mask.count_ones();
    if end > 65536 {
        return 0;
    }
    let bytes = &mut proof.requirements.resource_bytes[index as usize - 1];
    *bytes = (*bytes).max(end);
    1
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_structured_declaration(
    context: *mut core::ffi::c_void,
    uav: u32,
    id: u32,
    register: u32,
    space: u32,
    stride: u32,
    observations: u32,
) -> i32 {
    if context.is_null()
        || id >= if uav==0{128}else{32}
        || observations != 0
        || stride == 0
        || stride % 4 != 0
        || stride > 2048
        || uav > 1
    {
        return 0;
    }
    if !unsafe { &*context.cast::<NativeProof>() }.structured {
        return 0;
    }
    let admitted = if uav == 0 {
        unsafe { ql_shader_native_srv_declaration(context, id, register, space, 0) }
    } else {
        unsafe { ql_shader_native_uav_declaration(context, id, register, space, 0) }
    };
    if admitted == 0 {
        return 0;
    }
    let proof = unsafe { &mut *context.cast::<NativeProof>() };
    if uav == 0 {
        proof.srv_strides[id as usize] = stride;
    } else {
        proof.uav_strides[id as usize] = stride;
    }
    1
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_structured_access(
    context: *mut core::ffi::c_void,
    uav: u32,
    id: u32,
    register: u32,
    element: u32,
    offset: u32,
    swizzle: u32,
    mask: u32,
    observations: u32,
) -> i32 {
    if context.is_null()
        || id >= if uav==0{128}else{32}
        || observations != 0
        || uav > 1
        || offset % 4 != 0
        || mask == 0
        || mask & !15 != 0
    {
        return 0;
    }
    let proof = unsafe { &*context.cast::<NativeProof>() };
    if !proof.structured {
        return 0;
    }
    let stride = if uav == 0 {
        proof.srv_strides[id as usize]
    } else {
        proof.uav_strides[id as usize]
    };
    if stride == 0 {
        return 0;
    }
    let mut member_end = 0u64;
    for c in 0..4 {
        if mask & (1 << c) != 0 {
            let lane = if uav == 0 {
                (swizzle >> (2 * c)) & 3
            } else {
                c
            };
            member_end = member_end.max(u64::from(offset) + 4 * u64::from(lane + 1));
        }
    }
    let base = u64::from(element) * u64::from(stride) + u64::from(offset);
    if member_end > u64::from(stride)
        || base >= 65536
        || u64::from(element) * u64::from(stride) + member_end > 65536
    {
        return 0;
    }
    if uav == 0 {
        unsafe { ql_shader_native_srv_read(context, id, register, base as u32, swizzle, mask, 0) }
    } else {
        unsafe { ql_shader_native_uav_store(context, id, register, base as u32, mask, 0) }
    }
}

unsafe fn compile_driver_resources(
    request: *const NativeRequest, plan_bytes: u32, plan: *const NativeTablePlan,
    result_bytes: u32, output: *mut ShaderResult,
    requirements_bytes: u32, requirements: *mut NativeIoRequirements, indexed_uniforms: bool,
) -> i32 {
    if request.is_null() || plan.is_null() || output.is_null() || requirements.is_null()
        || plan_bytes as usize != core::mem::size_of::<NativeTablePlan>()
        || requirements_bytes as usize != core::mem::size_of::<NativeIoRequirements>()
        || result_bytes as usize != core::mem::size_of::<ShaderResult>()
        || !(request as usize).is_multiple_of(core::mem::align_of::<NativeRequest>())
        || !(plan as usize).is_multiple_of(core::mem::align_of::<NativeTablePlan>())
        || !(output as usize).is_multiple_of(core::mem::align_of::<ShaderResult>())
        || !(requirements as usize).is_multiple_of(core::mem::align_of::<NativeIoRequirements>())
    { return INVALID; }
    let Some(output_end) = (output as usize).checked_add(core::mem::size_of::<ShaderResult>()) else { return INVALID; };
    let Some(io_end) = (requirements as usize).checked_add(core::mem::size_of::<NativeIoRequirements>()) else { return INVALID; };
    if (output as usize) < io_end && (requirements as usize) < output_end { return INVALID; }
    let request_stage = unsafe { (*request).stage };
    if !matches!(request_stage, STAGE_VERTEX | STAGE_PIXEL) { return UNSUPPORTED; }
    let plan = unsafe { plan.read_unaligned() };
    let sampled = plan.flags & 1 != 0;
    if plan.version != TABLE_VERSION || plan.bytes as usize != core::mem::size_of::<NativeTablePlan>()
        || (if indexed_uniforms { !matches!(plan.flags, 2 | 3) } else { plan.flags != 1 })
        || plan.reserved != 0 || !(if indexed_uniforms { plan.bindings.valid_driver_resources(sampled) } else { plan.bindings.valid_sampled() }) { return INVALID; }
    let mut resources = NativeBindingRequirements::default();
    unsafe {
        compile_native_with_sampling(
            request, None, Some(plan.bindings), &mut resources, result_bytes, output,
            true, true, true, true, true, requirements,
            true, true, true, true, true, indexed_uniforms, false,
            request_stage == STAGE_VERTEX, request_stage == STAGE_VERTEX, sampled, indexed_uniforms, false, false, false, None,
        )
    }
}
/// The original sampled entry keeps its flag=1 frame contract.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompileSampledTextures(
    request: *const NativeRequest, plan_bytes: u32, plan: *const NativeTablePlan,
    result_bytes: u32, output: *mut ShaderResult, requirements_bytes: u32, requirements: *mut NativeIoRequirements,
) -> i32 { unsafe { compile_driver_resources(request,plan_bytes,plan,result_bytes,output,requirements_bytes,requirements,false) } }

/// Driver resource compilation uses flag2 for indexed uniform descriptors and
/// flag3 to combine those descriptors with the sampled-texture binding plan.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompileDriverResources(
    request: *const NativeRequest, plan_bytes: u32, plan: *const NativeTablePlan,
    result_bytes: u32, output: *mut ShaderResult, requirements_bytes: u32, requirements: *mut NativeIoRequirements,
) -> i32 { unsafe { compile_driver_resources(request,plan_bytes,plan,result_bytes,output,requirements_bytes,requirements,true) } }

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_sampled(context: *const core::ffi::c_void) -> i32 {
    i32::from(!context.is_null() && unsafe { &*context.cast::<NativeProof>() }.sampled)
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_sampled_declaration(
    context: *mut core::ffi::c_void, sampler: u32, id: u32, register: u32, space: u32, observations: u32,
) -> i32 {
    unsafe{ql_shader_native_sampled_range_declaration(context,sampler,id,register,space,register,observations)}
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_sampled_range_declaration(context:*mut core::ffi::c_void,sampler:u32,id:u32,register:u32,space:u32,last:u32,observations:u32)->i32 {
    if last<register{return 0;}
    if context.is_null() || id >= if sampler==0{128}else{32} || observations != 0 || sampler > 1 { return 0; }
    let proof = unsafe { &mut *context.cast::<NativeProof>() };
    if !proof.sampled { return 0; }
    let visibility = match proof.stage { STAGE_VERTEX=>1,STAGE_PIXEL=>5,STAGE_GEOMETRY=>4,STAGE_HULL=>2,STAGE_DOMAIN=>3,_=>0 };
    let Some(plan) = proof.binding_plan.as_ref() else { return 0; };
    let kind = if sampler != 0 { BINDING_SAMPLER } else { BINDING_SAMPLED_IMAGE };
    let Some(index) = plan.bindings[..plan.count as usize].iter().position(|p|
        (p.kind == kind || p.kind==if sampler!=0{BINDING_SAMPLER_ARRAY}else{BINDING_IMAGE_ARRAY} || (sampler == 0 && proof.indexed_uniforms && p.kind == BINDING_DESCRIPTOR_SRV)) && finite_declaration_last(*p,register,last).is_some() && p.space == space
            && (p.visibility == 0 || p.visibility == visibility)) else { return 0; };
    let last=finite_declaration_last(plan.bindings[index],register,last).expect("selected finite sampled range");
    let (bindings, registers) = if sampler != 0 {
        (&mut proof.sampler_bindings[..], &mut proof.sampler_registers[..])
    } else { (&mut proof.image_bindings[..], &mut proof.image_registers[..]) };
    if bindings[id as usize] != 0 || (sampler == 0 && plan.bindings[index].kind!=BINDING_IMAGE_ARRAY && proof.srv_bindings.contains(&(index as u32 + 1))) { return 0; }
    bindings[id as usize] = index as u32 + 1;
    registers[id as usize] = register;
    if sampler==0{proof.image_ranges[id as usize]=last-register+1;proof.image_shapes[id as usize]=0x302;}else{proof.sampler_ranges[id as usize]=last-register+1;}
    1
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_image_shape(context:*mut core::ffi::c_void,id:u32,shape:u32)->i32{
    if context.is_null() || id>=128 || !matches!(shape>>8,1..=3) || !matches!(shape&255,1|2|3|4|0x11|0x12|0x14|0x22|0x32){return 0;}
    let proof=unsafe{&mut *context.cast::<NativeProof>()};
    if proof.image_bindings[id as usize]==0{return 0;}
    proof.image_shapes[id as usize]=shape;1
}
/// Driver-visible image shape for tracking the actual source lanes of a texture instruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_declared_image_shape(context: *const core::ffi::c_void, id: u32) -> u32 {
    if context.is_null() || id >= 128 { return 0; }
    let proof = unsafe { &*context.cast::<NativeProof>() };
    proof.image_shapes[id as usize] & 0x3f
}
/// LOD derivatives use spatial coordinates, excluding array-layer components.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_lod_coordinates(context:*mut core::ffi::c_void,id:u32)->u32{
 if context.is_null() || id>=128{return 0;}let proof=unsafe{&mut *context.cast::<NativeProof>()};
 let binding=proof.image_bindings[id as usize];if !proof.sampled || binding==0{return 0;}
 let coordinates=match proof.image_shapes[id as usize]&191{1|0x11=>1,2|0x12=>2,3|4|0x14=>3,_=>0};
 if coordinates!=0{proof.lod_images|=1u64<<(binding-1);}coordinates
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_image_comparison(context:*mut core::ffi::c_void,id:u32)->i32{
    if context.is_null() || id>=128{return 0;}
    let proof=unsafe{&mut *context.cast::<NativeProof>()};
    if proof.image_bindings[id as usize]==0 || proof.image_shapes[id as usize]>>8!=3{return 0;}
    proof.image_shapes[id as usize]|=64;1
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_sampler_mode(context:*mut core::ffi::c_void,id:u32,comparison:u32)->i32{
    if context.is_null() || id>=32 || comparison>1{return 0;}
    let proof=unsafe{&mut *context.cast::<NativeProof>()};
    if proof.sampler_bindings[id as usize]==0{return 0;}
    proof.sampler_comparison[id as usize]=comparison!=0;1
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_sampled_access(
    context: *mut core::ffi::c_void, image: u32, image_register: u32,
    sampler: u32, sampler_register: u32, observations: u32,
) -> i32 {
    if context.is_null() || image >= 128 || sampler >= 32 || observations != 0 { return 0; }
    let proof = unsafe { &mut *context.cast::<NativeProof>() };
    let image_binding = proof.image_bindings[image as usize];
    let sampler_binding = proof.sampler_bindings[sampler as usize];
    if !proof.sampled || image_binding == 0 || sampler_binding == 0
        || proof.image_registers[image as usize] != image_register
        || proof.sampler_registers[sampler as usize] != sampler_register { return 0; }
    proof.sampled_images |= 1u64 << (image_binding - 1);
    proof.image_used[image as usize]=1;
    proof.sampled_samplers |= 1u64 << (sampler_binding - 1);
    proof.sampler_used[sampler as usize]=true;
    1
}

/// Typed loads consume an image descriptor independently of any sampler binding.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_image_access(context: *mut core::ffi::c_void,image: u32,register: u32,observations: u32) -> i32 {
    if context.is_null() || image >= 128 || observations != 0 { return 0; }
    let proof = unsafe { &mut *context.cast::<NativeProof>() };
    let binding = proof.image_bindings[image as usize];
    if !proof.sampled || binding == 0 || !register.checked_sub(proof.image_registers[image as usize]).is_some_and(|i|i<proof.image_ranges[image as usize].max(1)) { return 0; }
    proof.sampled_images |= 1u64 << (binding - 1);
    proof.image_used[image as usize]=1;
    1
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_srv_descriptor(context: *const core::ffi::c_void,id: u32) -> i32 {
    if context.is_null() || id >= 128 { return 0; }
    let proof = unsafe { &*context.cast::<NativeProof>() };
    let index = proof.srv_bindings[id as usize];
    i32::from(proof.indexed_uniforms && index != 0 && proof.binding_plan.as_ref().is_some_and(|p| p.bindings[index as usize - 1].kind == BINDING_DESCRIPTOR_SRV))
}
/// The retained descriptor range supplies runtime bounds, including null reads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_srv_descriptor_read(context: *mut core::ffi::c_void,id: u32,register: u32,swizzle: u32,mask: u32,observations: u32) -> i32 {
    if unsafe { ql_shader_native_srv_descriptor(context,id) } == 0 || observations != 0 || mask == 0 || mask & !15 != 0 || swizzle & !255 != 0 { return 0; }
    let proof = unsafe { &mut *context.cast::<NativeProof>() };
    if proof.srv_registers[id as usize] != register { return 0; }
    let index = proof.srv_bindings[id as usize] as usize - 1;
    proof.storage_srvs |= 1u64 << index;
    proof.requirements.resource_bytes[index] = proof.requirements.resource_bytes[index].max(4);
    1
}

/// Separate exact compute frame; older graphics and static compute contracts remain stable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompileComputeResources(
    request: *const NativeRequest, plan_bytes: u32, plan: *const NativeTablePlan,
    result_bytes: u32, output: *mut ShaderResult, requirements_bytes: u32, requirements: *mut NativeBindingRequirements,
) -> i32 {
    if request.is_null() || plan.is_null() || output.is_null() || requirements.is_null()
        || plan_bytes as usize != core::mem::size_of::<NativeTablePlan>()
        || requirements_bytes as usize != core::mem::size_of::<NativeBindingRequirements>()
        || result_bytes as usize != core::mem::size_of::<ShaderResult>() { return INVALID; }
    if !(request as usize).is_multiple_of(core::mem::align_of::<NativeRequest>())
        || !(output as usize).is_multiple_of(core::mem::align_of::<ShaderResult>())
        || !(requirements as usize).is_multiple_of(core::mem::align_of::<NativeBindingRequirements>()) { return INVALID; }
    let Some(result_end)=(output as usize).checked_add(core::mem::size_of::<ShaderResult>()) else { return INVALID; };
    let Some(bounds_end)=(requirements as usize).checked_add(core::mem::size_of::<NativeBindingRequirements>()) else { return INVALID; };
    if (output as usize)<bounds_end && (requirements as usize)<result_end { return INVALID; }
    if unsafe { (*request).stage } != STAGE_COMPUTE { return UNSUPPORTED; }
    let plan = unsafe { plan.read_unaligned() };
    if plan.version != TABLE_VERSION || plan.bytes as usize != core::mem::size_of::<NativeTablePlan>()
        || !matches!(plan.flags,4|5|6) || plan.reserved != 0 || !(if plan.flags==6 {plan.bindings.valid_graphics_resources()}else{plan.bindings.valid_compute_resources()}) { return INVALID; }
    unsafe { compile_native_with_sampling(request,None,Some(plan.bindings),requirements,result_bytes,output,
        true,true,false,false,false,core::ptr::null_mut(),false,false,false,false,false,false,false,false,false,plan.flags==6,true,true,plan.flags>=5,false,None) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_compute_buffer_access(context: *mut core::ffi::c_void,uav: u32,id: u32,register: u32) -> i32 {
    if context.is_null() || uav > 1 || id >= if uav==0{128}else{32} { return 0; }
    let proof = unsafe { &mut *context.cast::<NativeProof>() };
    if !proof.compute_resources && !proof.general_graphics { return 0; }
    let (bindings,registers) = if uav != 0 { (&proof.uav_bindings[..],&proof.uav_registers[..]) } else { (&proof.srv_bindings[..],&proof.srv_registers[..]) };
    let index = bindings[id as usize];
    if index == 0 || !(register.checked_sub(registers[id as usize]).is_some_and(|v|v<if uav!=0{proof.uav_ranges[id as usize].max(1)}else{proof.srv_ranges[id as usize].max(1)})) { return 0; }
    if uav != 0 { proof.storage_uavs |= 1u64 << (index-1);proof.uav_used[id as usize]=1; } else { proof.storage_srvs |= 1u64 << (index-1);proof.srv_used[id as usize]=1; }
    proof.requirements.resource_bytes[index as usize-1] = 4;1
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_storage_image_declaration(context:*mut core::ffi::c_void,id:u32,register:u32,space:u32,observations:u32)->i32{
    if context.is_null() || id>=32 || observations!=0{return 0;}
    let proof=unsafe{&*context.cast::<NativeProof>()};if !proof.sampled || !(proof.compute_resources||proof.general_graphics){return 0;}
    if unsafe{ql_shader_native_uav_declaration(context,id,register,space,0)}==0{return 0;}
    let proof=unsafe{&mut *context.cast::<NativeProof>()};let index=proof.uav_bindings[id as usize];
    if proof.binding_plan.as_ref().is_none_or(|p|!matches!(p.bindings[index as usize-1].kind,BINDING_DESCRIPTOR_UAV|BINDING_UAV_ARRAY)){return 0;}
    proof.storage_image_declarations[id as usize]=true;1
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_storage_image_shape(context:*mut core::ffi::c_void,id:u32,shape:u32)->i32{
    if context.is_null() || id>=32 || !matches!(shape>>8,1..=3) || !matches!(shape&255,1|2|3|0x11|0x12){return 0;}
    let proof=unsafe{&mut *context.cast::<NativeProof>()};if !proof.storage_image_declarations[id as usize]{return 0;}
    proof.storage_image_shapes[id as usize]=shape as u16;1
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_typed_declaration(context:*mut core::ffi::c_void,uav:u32,id:u32,register:u32,space:u32,format:u32,observations:u32)->i32{
    if context.is_null() || id>=if uav==0{128}else{32} || uav>1 || observations!=0 || !matches!(format,41|42|43){return 0;}
    let proof=unsafe{&mut *context.cast::<NativeProof>()};if !proof.typed_buffers{return 0;}
    let admitted=if uav!=0{unsafe{ql_shader_native_uav_declaration(context,id,register,space,0)}}else{unsafe{ql_shader_native_srv_declaration(context,id,register,space,0)}};
    if admitted==0{return 0;}
    let proof=unsafe{&mut *context.cast::<NativeProof>()};let index=if uav!=0{proof.uav_bindings[id as usize]}else{proof.srv_bindings[id as usize]};
    let previous=proof.buffer_formats.0[index as usize-1];
    let array=proof.binding_plan.as_ref().is_some_and(|p|p.bindings[index as usize-1].kind==if uav==0{BINDING_IMAGE_ARRAY}else{BINDING_UAV_ARRAY});
    if previous!=0 && previous!=format as u16 && !array{return 0;}
    proof.buffer_formats.0[index as usize-1]=format as u16;
    if uav==0{proof.srv_formats[id as usize]=format;}else{proof.uav_formats[id as usize]=format;}1
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_uav_access(context:*mut core::ffi::c_void,id:u32,access:u32)->i32{
    if context.is_null() || id>=32 || access&!u32::from(RESOURCE_ACCESS_MASK)!=0{return 0;}
    let proof=unsafe{&mut *context.cast::<NativeProof>()};if proof.uav_bindings[id as usize]==0 || (access&u32::from(RESOURCE_ACCESS_ATOMIC)!=0 && (proof.uav_formats[id as usize]==41 || proof.storage_image_shapes[id as usize]>>8==3)){return 0;}
    proof.uav_used[id as usize]=1;proof.uav_access[id as usize]|=access as u16;1
}

/// General graphics instructions are translated and validated upstream. This
/// boundary owns R0 signatures and driver resource/view requirements only.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompileGraphicsResources(
 request:*const NativeRequest,plan_bytes:u32,plan:*const NativeTablePlan,result_bytes:u32,output:*mut ShaderResult,
 requirements_bytes:u32,requirements:*mut NativeIoRequirements)->i32{
 if request.is_null() || plan.is_null() || output.is_null() || requirements.is_null()
   || plan_bytes as usize!=core::mem::size_of::<NativeTablePlan>() || result_bytes as usize!=core::mem::size_of::<ShaderResult>()
   || requirements_bytes as usize!=core::mem::size_of::<NativeIoRequirements>() {return INVALID;}
 if !(request as usize).is_multiple_of(core::mem::align_of::<NativeRequest>()) || !(output as usize).is_multiple_of(core::mem::align_of::<ShaderResult>()) || !(requirements as usize).is_multiple_of(core::mem::align_of::<NativeIoRequirements>()){return INVALID;}
 let Some(end)=(output as usize).checked_add(core::mem::size_of::<ShaderResult>())else{return INVALID;};
 let Some(io_end)=(requirements as usize).checked_add(core::mem::size_of::<NativeIoRequirements>())else{return INVALID;};
 if (output as usize)<io_end && (requirements as usize)<end{return INVALID;}
 if !matches!(unsafe{(*request).stage},STAGE_VERTEX|STAGE_PIXEL|STAGE_GEOMETRY|STAGE_HULL|STAGE_DOMAIN){return UNSUPPORTED;}
 let plan=unsafe{plan.read_unaligned()};if plan.version!=TABLE_VERSION || plan.bytes as usize!=core::mem::size_of::<NativeTablePlan>() || plan.flags!=6 || plan.reserved!=0 || !plan.bindings.valid_graphics_resources(){return INVALID;}
 let mut resources=NativeBindingRequirements::default();
 unsafe{compile_native_with_sampling(request,None,Some(plan.bindings),&mut resources,result_bytes,output,
 true,true,false,false,false,requirements,false,false,true,true,false,false,false,false,false,true,true,false,true,true,None)}
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompileMappedResources(
 request:*const NativeRequest,plan_bytes:u32,plan:*const NativeMappedPlan,result_bytes:u32,output:*mut ShaderResult,
 requirements_bytes:u32,requirements:*mut NativeIoRequirements)->i32{
 if request.is_null() || plan.is_null() || output.is_null() || requirements.is_null()
  || plan_bytes as usize!=core::mem::size_of::<NativeMappedPlan>() || result_bytes as usize!=core::mem::size_of::<ShaderResult>()
  || requirements_bytes as usize!=core::mem::size_of::<NativeIoRequirements>(){return INVALID;}
 if !(request as usize).is_multiple_of(core::mem::align_of::<NativeRequest>()) || !(output as usize).is_multiple_of(core::mem::align_of::<ShaderResult>()) || !(requirements as usize).is_multiple_of(core::mem::align_of::<NativeIoRequirements>()){return INVALID;}
 let Some(end)=(output as usize).checked_add(core::mem::size_of::<ShaderResult>())else{return INVALID;};let Some(io_end)=(requirements as usize).checked_add(core::mem::size_of::<NativeIoRequirements>())else{return INVALID;};
 if (output as usize)<io_end && (requirements as usize)<end{return INVALID;}
 if !matches!(unsafe{(*request).stage},STAGE_VERTEX|STAGE_PIXEL|STAGE_GEOMETRY|STAGE_HULL|STAGE_DOMAIN|STAGE_COMPUTE){return UNSUPPORTED;}
 let frame=unsafe{plan.read_unaligned()};let physical=frame.physical;
 if frame.version!=MAPPED_VERSION || frame.bytes as usize!=core::mem::size_of::<NativeMappedPlan>() || frame.reserved!=0
  || physical.version!=TABLE_VERSION || physical.bytes as usize!=core::mem::size_of::<NativeTablePlan>() || physical.flags!=6 || physical.reserved!=0 || !physical.bindings.valid_graphics_resources()
  || frame.logical_count==0 || frame.logical_count as usize>MAX_INPUT/core::mem::size_of::<NativeLogicalBinding>(){return INVALID;}
 let mut mapping=match unsafe{snapshot(frame.logical,frame.logical_count as usize)}{Ok(v)=>v,Err(e)=>return e};
 if mapping.iter().any(|p|!p.valid(&physical.bindings)){return INVALID;}
 mapping.sort_unstable_by_key(|p|(p.resource_class,p.space,p.register));
 if mapping.windows(2).any(|p|p[0].resource_class==p[1].resource_class && p[0].space==p[1].space && u64::from(p[0].register)+u64::from(p[0].count)>u64::from(p[1].register)){return INVALID;}
 let stream_output=if frame.stream_output.is_null(){None}else{Some(unsafe{frame.stream_output.read_unaligned()})};
 let compute=unsafe{(*request).stage}==STAGE_COMPUTE;if compute && stream_output.is_some(){return INVALID;}
 let mut resources=NativeBindingRequirements::default();
 let status=unsafe{compile_native_mapped_with_sampling(request,None,Some(physical.bindings),&mut resources,result_bytes,output,
 true,true,false,false,false,if compute{core::ptr::null_mut()}else{requirements},false,false,true,true,false,false,false,false,false,true,true,compute,true,!compute,stream_output,Some(&mapping))};
 if compute && status>=0{unsafe{requirements.write(NativeIoRequirements{resource_bytes:resources.resource_bytes,..NativeIoRequirements::default()})};}status
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_general_graphics(context:*const core::ffi::c_void)->i32{
 i32::from(!context.is_null() && unsafe{&*context.cast::<NativeProof>()}.general_graphics)
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_general_io(context:*mut core::ffi::c_void,role:u32,register:u32,swizzle:u32,mask:u32)->i32{
 if context.is_null() || register>=32{return 0;}let proof=unsafe{&mut *context.cast::<NativeProof>()};if !proof.general_graphics{return 0;}
 if role==USE_INPUT_READ {let mut used=0;for lane in 0..4{if mask&(1<<lane)!=0{used|=1<<((swizzle>>(2*lane))&3);}}proof.read_inputs[register as usize]|=used&proof.inputs[register as usize];1}
 else if role==USE_OUTPUT_WRITE {proof.written_outputs[register as usize]|=mask&proof.outputs[register as usize];1}else{0}
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_general_resource(context:*mut core::ffi::c_void,kind:u32,id:u32,register:u32)->i32{
 if context.is_null() || id>=if kind==0{128}else{32}{return 0;}let proof=unsafe{&mut *context.cast::<NativeProof>()};if !proof.general_graphics && !(proof.compute_resources && proof.sampled){return 0;}
 if kind==2 {let binding=proof.sampler_bindings[id as usize];if binding==0 || !register.checked_sub(proof.sampler_registers[id as usize]).is_some_and(|i|i<proof.sampler_ranges[id as usize].max(1)){return 0;}proof.sampled_samplers|=1u64<<(binding-1);proof.sampler_used[id as usize]=true;return 1;}
 if kind==1 && proof.storage_image_declarations[id as usize]{let index=proof.uav_bindings[id as usize];if index==0 || !register.checked_sub(proof.uav_registers[id as usize]).is_some_and(|v|v<proof.uav_ranges[id as usize]){return 0;}proof.storage_images|=1u64<<(index-1);return 1;}
 if kind==0 && proof.image_bindings[id as usize]!=0{return unsafe{ql_shader_native_image_access(context,id,register,0)};}
 unsafe{ql_shader_native_compute_buffer_access(context,kind,id,register)}
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_hull_output_phase(context:*mut core::ffi::c_void){
 if !context.is_null(){unsafe{&mut *context.cast::<NativeProof>()}.explicit_hull_outputs=true;}
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_tessellation_info(context:*mut core::ffi::c_void,kind:u32,value:u32)->i32{
 if context.is_null() || kind>=5 || value==0 || value>if kind<2{32}else if kind==2{3}else{4}{return 0;}
 let proof=unsafe{&mut *context.cast::<NativeProof>()};if !matches!(proof.stage,STAGE_HULL|STAGE_DOMAIN) || proof.tessellation[kind as usize]!=0{return 0;}
 proof.tessellation[kind as usize]=value;1
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_geometry_stream(context:*const core::ffi::c_void,stream:u32)->i32{if context.is_null() || stream>=4{return 0;}let proof=unsafe{&*context.cast::<NativeProof>()};i32::from(proof.stage==STAGE_GEOMETRY && (stream==0 || proof.geometry_stream_output))}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_shader_native_array_index(context:*const core::ffi::c_void,kind:u32,id:u32)->i32{
    if context.is_null()||id>=if kind==0{128}else{32}{return 0;}
    let p=unsafe{&*context.cast::<NativeProof>()};let id=id as usize;
    let (binding,array,range)=match kind{
        0=>(if p.image_bindings[id]!=0{p.image_bindings[id]}else{p.srv_bindings[id]},BINDING_IMAGE_ARRAY,p.image_ranges[id].max(p.srv_ranges[id])),
        1=>(p.uav_bindings[id],BINDING_UAV_ARRAY,p.uav_ranges[id]),
        2=>(p.sampler_bindings[id],BINDING_SAMPLER_ARRAY,p.sampler_ranges[id]),
        3=>(p.constant_bindings[id],BINDING_CBV_ARRAY,p.constant_ranges[id]),
        _=>return 0,
    };
    i32::from(range>1 || binding!=0 && range==1 && p.binding_plan.as_ref().is_some_and(|plan|{
        let slot=plan.bindings[binding as usize-1];slot.kind==array && slot.words==1
    }))
}

/// Original R0 stream-output declarations select copied output registers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn QemuLightningShaderNativeCompileGeometryStreamOutput(
 request:*const NativeRequest,plan_bytes:u32,plan:*const NativeTablePlan,so_bytes:u32,so:*const NativeStreamOutputPlan,
 result_bytes:u32,output:*mut ShaderResult,requirements_bytes:u32,requirements:*mut NativeIoRequirements)->i32{
 if request.is_null() || plan.is_null() || so.is_null() || output.is_null() || requirements.is_null()
  || plan_bytes as usize!=core::mem::size_of::<NativeTablePlan>() || so_bytes as usize!=core::mem::size_of::<NativeStreamOutputPlan>()
  || result_bytes as usize!=core::mem::size_of::<ShaderResult>() || requirements_bytes as usize!=core::mem::size_of::<NativeIoRequirements>()
  || !(request as usize).is_multiple_of(core::mem::align_of::<NativeRequest>()) || !(output as usize).is_multiple_of(core::mem::align_of::<ShaderResult>())
  || !(requirements as usize).is_multiple_of(core::mem::align_of::<NativeIoRequirements>()){return INVALID;}
 if unsafe{(*request).stage}!=STAGE_GEOMETRY{return UNSUPPORTED;}
 let plan=unsafe{plan.read_unaligned()};let so=unsafe{so.read_unaligned()};
 if plan.version!=TABLE_VERSION || plan.bytes as usize!=core::mem::size_of::<NativeTablePlan>() || plan.flags!=6 || plan.reserved!=0 || !plan.bindings.valid_graphics_resources(){return INVALID;}
 let mut resources=NativeBindingRequirements::default();
 unsafe{compile_native_with_sampling(request,None,Some(plan.bindings),&mut resources,result_bytes,output,
 true,true,false,false,false,requirements,false,false,true,true,false,false,false,false,false,true,true,false,true,true,Some(so))}
}

// Component capture is a compiler lowering, independent of shader arithmetic.
// Raster outputs keep their original interface; extra packed outputs carry the
// selected lanes immediately before EmitVertex, after the upstream epilogue.
pub(super) fn lower_stream_output(data:&[u8],plan:&NativeStreamOutputPlan,signatures:&[NativeSignature])->Option<Vec<u8>>{
 if data.len()%4!=0 || !plan.valid(signatures){return None;}
 let words:Vec<u32>=data.chunks_exact(4).map(|b|u32::from_le_bytes(b.try_into().unwrap())).collect();
 if words.len()<5 || words[0]!=SPIRV_MAGIC{return None;}
 let mut instructions=Vec::new();let mut at=5;
 while at<words.len(){let n=(words[at]>>16)as usize;if n==0 || n>words.len()-at{return None;}instructions.push((at,&words[at..at+n]));at+=n;}
 let entry=instructions.iter().find_map(|(_,w)|if w[0]&65535==15 && w.len()>=5 && w[1]==3{Some(w[2])}else{None})?;
 let decoration=|id:u32,kind:u32|instructions.iter().find_map(|(_,w)|if w.len()==4 && w[0]&65535==71 && w[1]==id && w[2]==kind{Some(w[3])}else{None});
 let mut occupied=[0u32;32];let mut variables=Vec::new();
 for (_,w) in &instructions {if w.len()==4 && w[0]&65535==59 && w[3]==3 {
  let pointer=spirv_definition(&words,w[1],32,1)?;if pointer.len()!=4 || pointer[2]!=3{return None;}
  let (scalar,count)=shader_vector32_shape(&words,pointer[3])?;let loc=decoration(w[2],30);let component=decoration(w[2],31).unwrap_or(0);
  if let Some(loc)=loc {if loc>=32 || component+count>4{return None;}occupied[loc as usize]|=((1<<count)-1)<<component;}
  variables.push((w[2],pointer[3],scalar,count,loc,decoration(w[2],11)));
 }}
 let mut next=words[3];let mut annotations=Vec::new();let mut declarations=Vec::new();let mut stores=Vec::new();let mut added=Vec::new();let mut offsets=[0u32;4];let mut types=Vec::new();
 fn emit(dst:&mut Vec<u32>,op:u32,args:&[u32]){dst.push(((args.len()as u32+1)<<16)|op);dst.extend_from_slice(args);}
 fn id(next:&mut u32)->Option<u32>{let value=*next;*next=next.checked_add(1)?;Some(value)}
 for e in &plan.elements[..plan.count as usize]{
  let offset=offsets[e.slot as usize];let count=e.mask.count_ones();offsets[e.slot as usize]=offset.checked_add(4*count)?;
  if e.register==u32::MAX {continue;}
  let signature=signatures.iter().find(|s|s.register==e.register)?;
  let source=variables.iter().find(|v|match signature.system_value{SYSTEM_NONE=>v.4==Some(e.register),SYSTEM_POSITION=>v.5==Some(0),SYSTEM_LAYER=>v.5==Some(9),SYSTEM_VIEWPORT=>v.5==Some(10),_=>false})?;
  let mut indices=Vec::new();for lane in 0..4 {if e.mask&(1<<lane)!=0 {indices.push((signature.mask&((1<<lane)-1)).count_ones());}}
  if indices.iter().any(|&i|i>=source.3){return None;}
  let mut packed=None;for (location,mask) in occupied.iter_mut().enumerate(){for component in 0..=4-count {let bits=((1<<count)-1)<<component;if *mask&bits==0{*mask|=bits;packed=Some((location as u32,component));break;}}if packed.is_some(){break;}}
  let (location,component)=packed?;
  let ty=if count==1{source.2}else if let Some(&(_,_,ty))=types.iter().find(|&&(scalar,n,_)|scalar==source.2 && n==count){ty}else{
   let existing=instructions.iter().find_map(|(_,w)|if w.len()==4 && w[0]&65535==23 && w[2]==source.2 && w[3]==count {Some(w[1])}else{None});
   let ty=if let Some(ty)=existing{ty}else{let ty=id(&mut next)?;emit(&mut declarations,23,&[ty,source.2,count]);ty};types.push((source.2,count,ty));ty
  };
  let ptr=id(&mut next)?;let output=id(&mut next)?;emit(&mut declarations,32,&[ptr,3,ty]);emit(&mut declarations,59,&[ptr,output,3]);added.push(output);
  for (kind,value) in [(30,location),(31,component),(36,e.slot),(37,plan.strides[e.slot as usize]),(35,offset)]{emit(&mut annotations,71,&[output,kind,value]);}
  if e.stream!=0{emit(&mut annotations,71,&[output,29,e.stream]);}
  stores.push((source.0,source.1,source.3,ty,output,indices,e.stream));
 }
 if added.is_empty(){return None;}
 let cap_at=instructions.iter().find(|(_,w)|w[0]&65535!=17)?.0;
 let mode_at=instructions.iter().filter(|(_,w)|w[0]&65535==16).map(|(a,w)|a+w.len()).max()?;
 let annotation_at=instructions.iter().find(|(_,w)|matches!(w[0]&65535,19..=39|41..=52|59))?.0;
 let declarations_at=instructions.iter().find(|(_,w)|w[0]&65535==54)?.0;
 let has_cap=instructions.iter().any(|(_,w)|w==&[0x20011,53]);
 let mut output=words[..5].to_vec();
 for (at,w) in instructions {
  if at==cap_at{if !has_cap{emit(&mut output,17,&[53]);}if plan.elements[..plan.count as usize].iter().any(|e|e.stream!=0) && !words.windows(2).any(|w|w==[0x20011,54]){emit(&mut output,17,&[54]);}}
  if at==mode_at{emit(&mut output,16,&[entry,11]);}
  if at==annotation_at{output.extend_from_slice(&annotations);}
  if at==declarations_at{output.extend_from_slice(&declarations);}
  if w[0]&65535==15 && w[2]==entry {let mut operands=w[1..].to_vec();operands.extend_from_slice(&added);emit(&mut output,15,&operands);continue;}
  if matches!(w[0]&65535,218|220) {
   let stream=if w[0]&65535==218{0}else{let c=spirv_definition(&words,w[1],43,2)?;if c.len()!=4{return None;}c[3]};
   for (source,source_ty,source_count,ty,target,indices,capture_stream) in &stores{
    if *capture_stream!=stream{continue;}
    let load=id(&mut next)?;emit(&mut output,61,&[*source_ty,load,*source]);
    let value=if *source_count==1{load}else{let value=id(&mut next)?;if indices.len()==1{emit(&mut output,81,&[*ty,value,load,indices[0]]);}else{let mut args=vec![*ty,value,load,load];args.extend_from_slice(indices);emit(&mut output,79,&args);}value};
    emit(&mut output,62,&[*target,value]);
   }
  }
  output.extend_from_slice(w);
 }
 output[3]=next;Some(output.into_iter().flat_map(u32::to_le_bytes).collect())
}

fn counter_slots(code:&[u8])->Option<u64>{
    if code.len()<20 || code.len()%4!=0{return None;}
    let mut at=5;let mut slots=0;
    while at<code.len()/4{
        let instruction=super::word(code,at);let count=(instruction>>16) as usize;
        if count==0 || count>code.len()/4-at{return None;}
        if instruction&65535==71 && count==4 && super::word(code,at+2)==33 {
            let binding=super::word(code,at+3);
            if (UAV_COUNTER_BINDING_BASE..UAV_COUNTER_BINDING_BASE+64).contains(&binding){slots|=1u64<<(binding-UAV_COUNTER_BINDING_BASE);}
        }
        at+=count;
    }
    Some(slots)
}
