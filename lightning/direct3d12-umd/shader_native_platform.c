/* Module: lightning.direct3d12_umd.shader_native_platform
 * Purpose: Marshal real R0 tokens/signatures to genuine upstream compiler helpers.
 * Created: 2026-10-24
 * Architecture: Rust owns admission/snapshots. Canonical names below come only
 * from authoritative scalar SystemValue enums. PS0 keeps its genuine unnamed color
 * output without inventing a TARGET enum or HLSL semantic.
 * No container bytes, signature names or scanner results are synthesized.
 */
#define VKD3D_DBG_CHANNEL VKD3D_DBG_CHANNEL_SHADER
#include "vkd3d_shader_private.h"
#include "shader_platform_internal.h"
#include "shader_native_contract.h"
#include <spirv/unified1/spirv.h>
extern int32_t ql_shader_native_admit_declaration(const QL_SHADER_NATIVE_REQUEST *, void *context,
    uint32_t operation, uint32_t register_index, uint32_t mask,
    uint32_t system_value, uint32_t observations);
extern int32_t ql_shader_native_observe_use(void *context, uint32_t role,
    uint32_t register_index, uint32_t swizzle, uint32_t destination_mask, uint32_t observations);
extern int32_t ql_shader_native_admit_pixel_instruction(void *context, uint32_t operation,
    uint32_t observations);
extern int32_t ql_shader_native_admit_compute_group(void *context, uint32_t stage,
    uint32_t x, uint32_t y, uint32_t z);
extern int32_t ql_shader_native_constant_declaration(void *context,uint32_t id,uint32_t reg,uint32_t space,uint32_t vectors,uint32_t observations);
extern int32_t ql_shader_native_constant_read(void *context,uint32_t id,uint32_t reg,uint32_t vector,uint32_t swizzle,uint32_t mask,uint32_t observations);
extern int32_t ql_shader_native_constant_read_indexed(void*,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t);
extern int32_t ql_shader_native_srv_declaration(void*,uint32_t,uint32_t,uint32_t,uint32_t);
extern int32_t ql_shader_native_srv_range(void*,uint32_t,uint32_t);
extern int32_t ql_shader_native_srv_read(void*,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t);
extern int32_t ql_shader_native_uav_declaration(void*,uint32_t,uint32_t,uint32_t,uint32_t);
extern int32_t ql_shader_native_uav_range(void*,uint32_t,uint32_t);
extern int32_t ql_shader_native_counter_access(const void*,uint32_t);
extern int32_t ql_shader_native_uav_store(void*,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t);
extern int32_t ql_shader_native_structured_declaration(void*,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t);
extern int32_t ql_shader_native_structured_access(void*,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t);
static uint32_t structured_immediate(const struct vkd3d_shader_src_param *src,uint32_t *invalid)
{
    const struct vkd3d_shader_register *r=&src->reg;
    *invalid|=r->type!=VKD3DSPR_IMMCONST || (r->immconst_type!=VKD3D_IMMCONST_SCALAR && r->immconst_type!=VKD3D_IMMCONST_VEC4) || r->lightning_extended_operand || r->modifier!=VKD3DSPRM_NONE || src->modifiers || r->idx[0].rel_addr || r->idx[1].rel_addr || r->idx[2].rel_addr;
    return r->immconst_uint[r->immconst_type==VKD3D_IMMCONST_SCALAR?0:src->swizzle&3];
}
int32_t ql_shader_native_inspect_constants(const QL_SHADER_NATIVE_REQUEST *,const QL_SHADER_NATIVE_CONSTANT_PLAN *,struct ql_shader_metadata *,void *);
int32_t ql_shader_native_translate_constants(const QL_SHADER_NATIVE_REQUEST *,const QL_SHADER_NATIVE_CONSTANT_PLAN *,struct ql_shader_output *);
int32_t ql_shader_native_inspect_bindings(const QL_SHADER_NATIVE_REQUEST *,const QL_SHADER_NATIVE_BINDING_PLAN *,struct ql_shader_metadata *,void *);
int32_t ql_shader_native_translate_bindings(const QL_SHADER_NATIVE_REQUEST *,const QL_SHADER_NATIVE_BINDING_PLAN *,struct ql_shader_output *);
static int32_t inspect_native_resources(const QL_SHADER_NATIVE_REQUEST *,BOOL,uint32_t,struct ql_shader_metadata *,void *);
static int32_t translate_native_resources(const QL_SHADER_NATIVE_REQUEST *,const QL_SHADER_NATIVE_CONSTANT_PLAN *,const QL_SHADER_NATIVE_BINDING_PLAN *,BOOL,const QL_SHADER_NATIVE_SO_PLAN *,struct ql_shader_output *,const QL_SHADER_NATIVE_LOGICAL_BINDING *,UINT);
_Static_assert(SpvCapabilityPhysicalStorageBufferAddresses==5347,"official physical-buffer capability");
_Static_assert(SpvCapabilitySampledBuffer==QL_SHADER_SPIRV_CAPABILITY_SAMPLED_BUFFER,"official sampled-buffer capability");
_Static_assert(SpvCapabilityImageQuery==QL_SHADER_SPIRV_CAPABILITY_IMAGE_QUERY,"official image-query capability");
_Static_assert(SpvCapabilityImageBuffer==QL_SHADER_SPIRV_CAPABILITY_IMAGE_BUFFER,"official image-buffer capability");
_Static_assert(SpvAddressingModelPhysicalStorageBuffer64==5348,"official physical-buffer addressing model");
_Static_assert(sizeof(DWORD) == sizeof(uint32_t), "upstream Windows DWORD token ABI");
_Static_assert(_Alignof(DWORD) == _Alignof(uint32_t), "upstream token alignment");
_Static_assert(VKD3D_SV_NONE == QL_SHADER_NATIVE_SYSTEM_NONE, "unnamed system value");
_Static_assert(VKD3D_SV_POSITION == QL_SHADER_NATIVE_SYSTEM_POSITION, "position system value");
_Static_assert(VKD3D_SV_VERTEX_ID == QL_SHADER_NATIVE_SYSTEM_VERTEX_ID, "vertex system value");
_Static_assert(VKD3D_SV_INSTANCE_ID == QL_SHADER_NATIVE_SYSTEM_INSTANCE_ID, "instance system value");
_Static_assert(VKD3D_TYPE_UINT == QL_SHADER_NATIVE_COMPONENT_UINT, "unsigned component type");
_Static_assert(VKD3D_TYPE_FLOAT == QL_SHADER_NATIVE_COMPONENT_FLOAT, "float component type");

extern int32_t ql_shader_native_stage_io(const void *);

static const char *system_name(uint32_t system_value)
{
    switch (system_value) {
        case QL_SHADER_NATIVE_SYSTEM_POSITION: return "SV_Position";
        case QL_SHADER_NATIVE_SYSTEM_CLIP_DISTANCE:return "SV_ClipDistance";
        case QL_SHADER_NATIVE_SYSTEM_CULL_DISTANCE:return "SV_CullDistance";
        case QL_SHADER_NATIVE_SYSTEM_LAYER: return "SV_RenderTargetArrayIndex";
        case QL_SHADER_NATIVE_SYSTEM_VIEWPORT:return "SV_ViewportArrayIndex";
        case QL_SHADER_NATIVE_SYSTEM_VERTEX_ID: return "SV_VertexID";
        case QL_SHADER_NATIVE_SYSTEM_INSTANCE_ID: return "SV_InstanceID";
        case QL_SHADER_NATIVE_SYSTEM_FRONT_FACE: return "SV_IsFrontFace";
        case QL_SHADER_NATIVE_SYSTEM_PRIMITIVE_ID: return "SV_PrimitiveID";
        case QL_SHADER_NATIVE_SYSTEM_SAMPLE_INDEX: return "SV_SampleIndex";
        default: return NULL;
    }
}

static int make_desc(const QL_SHADER_NATIVE_REQUEST *request,
    struct vkd3d_shader_signature_element inputs[QL_SHADER_NATIVE_SIGNATURE_LIMIT],
    struct vkd3d_shader_signature_element outputs[QL_SHADER_NATIVE_SIGNATURE_LIMIT],
    struct vkd3d_shader_signature_element patches[QL_SHADER_NATIVE_SIGNATURE_LIMIT],
    struct vkd3d_shader_desc *desc,BOOL stage_io)
{
    uint32_t role, index;

    if (request->input_count > QL_SHADER_NATIVE_SIGNATURE_LIMIT ||
        request->output_count > QL_SHADER_NATIVE_SIGNATURE_LIMIT || request->patch_count>QL_SHADER_NATIVE_SIGNATURE_LIMIT) {
        return VKD3D_ERROR_INVALID_ARGUMENT;
    }

    memset(desc, 0, sizeof(*desc));
    desc->byte_code = (const DWORD *)(const void *)request->tokens;
    desc->byte_code_size = (size_t)request->token_count * sizeof(*request->tokens);
    desc->input_signature.elements = inputs;
    desc->input_signature.element_count = request->input_count;
    desc->output_signature.elements = outputs;
    desc->output_signature.element_count = request->output_count;

    desc->patch_constant_signature.elements=patches;desc->patch_constant_signature.element_count=request->patch_count;
    for (role = 0; role < 3; ++role) {
        const QL_SHADER_NATIVE_SIGNATURE *source = role == 0 ? request->inputs : role==1?request->outputs:request->patches;
        struct vkd3d_shader_signature *target = role == 0 ? &desc->input_signature : role==1?&desc->output_signature:&desc->patch_constant_signature;

        for (index = 0; index < target->element_count; ++index) {
            struct vkd3d_shader_signature_element *entry = &target->elements[index];
            const QL_SHADER_NATIVE_SIGNATURE *original = &source[index];
            uint32_t system=original->system_value,semantic_index=0;
            if(role==2){
                if(system>=11 && system<=14){semantic_index=system-11;system=VKD3D_SV_TESS_FACTOR_QUADEDGE;}
                else if(system>=15 && system<=16){semantic_index=system-15;system=VKD3D_SV_TESS_FACTOR_QUADINT;}
                else if(system>=17 && system<=19){semantic_index=system-17;system=VKD3D_SV_TESS_FACTOR_TRIEDGE;}
                else if(system==20)system=VKD3D_SV_TESS_FACTOR_TRIINT;
                else if(system==21)system=VKD3D_SV_TESS_FACTOR_LINEDET;
                else if(system==22)system=VKD3D_SV_TESS_FACTOR_LINEDEN;
            }
            const char *name=role==2?(system==VKD3D_SV_NONE?"":system==VKD3D_SV_TESS_FACTOR_QUADINT || system==VKD3D_SV_TESS_FACTOR_TRIINT?"SV_InsideTessFactor":"SV_TessFactor"):system_name(system);

            /* This exact admitted R0 PS0 output has no semantic name. Upstream
             * maps its actual o0 register to target0 using semantic_index0;
             * empty name preserves absence and is not a guessed SV_Target. */
            if (request->stage == QL_SHADER_STAGE_PIXEL && role == 1 &&
                original->system_value == QL_SHADER_NATIVE_SYSTEM_NONE &&
                (original->register_index == QL_SHADER_NATIVE_PIXEL_COLOR_REGISTER || (stage_io && original->register_index<8))) {
                name = "";
            }
            /* R0 ordinary VS inputs carry an authoritative InputRegister and
             * lane/type data, but no HLSL semantic name. Preserve that absence;
             * upstream binds these actual registers to SPIR-V locations. */
            if(original->system_value==QL_SHADER_NATIVE_SYSTEM_NONE &&
                ((request->stage==QL_SHADER_STAGE_VERTEX && role==0) ||
                 (stage_io && ((request->stage==QL_SHADER_STAGE_VERTEX && role==1) || (request->stage==QL_SHADER_STAGE_PIXEL && role==0) || request->stage==QL_SHADER_STAGE_GEOMETRY || request->stage==QL_SHADER_STAGE_HULL || request->stage==QL_SHADER_STAGE_DOMAIN))))name="";
            if(stage_io && request->stage==QL_SHADER_STAGE_PIXEL && role==1 && original->register_index==UINT32_MAX && (original->component_type==QL_SHADER_NATIVE_COMPONENT_UINT || original->component_type==QL_SHADER_NATIVE_COMPONENT_FLOAT) && original->mask==1)name="";
            if (name == NULL) {
                return VKD3D_ERROR_INVALID_ARGUMENT;
            }

            memset(entry, 0, sizeof(*entry));
            entry->semantic_name = name;
            entry->semantic_index = role==2?semantic_index:request->stage==QL_SHADER_STAGE_PIXEL && role==1 ? original->register_index : 0;
            entry->sysval_semantic = system;
            entry->component_type = original->component_type;
            entry->register_index = original->register_index;
            entry->mask = original->mask;
            entry->min_precision = original->minimum_precision;
        }
        /* R0 identifies physical lanes,not HLSL semantic indices. Combine
         * disjoint entries of the same distance kind/register before upstream
         * creates its per-signature output stores. Otherwise a second packed
         * semantic can overwrite the first distance array elements. */
        if(stage_io){
            UINT count=0;
            for(UINT i=0;i<target->element_count;++i){struct vkd3d_shader_signature_element value=target->elements[i];
                const BOOL distance=value.sysval_semantic==VKD3D_SV_CLIP_DISTANCE || value.sysval_semantic==VKD3D_SV_CULL_DISTANCE;
                BOOL merged=FALSE;
                if(distance)for(UINT j=0;j<count;++j)if(target->elements[j].sysval_semantic==value.sysval_semantic && target->elements[j].register_index==value.register_index){target->elements[j].mask|=value.mask;merged=TRUE;break;}
                if(!merged)target->elements[count++]=value;
            }
            target->element_count=count;
            for(UINT i=0;i<count;++i){struct vkd3d_shader_signature_element *value=&target->elements[i];
                if(value->sysval_semantic!=VKD3D_SV_CLIP_DISTANCE && value->sysval_semantic!=VKD3D_SV_CULL_DISTANCE)continue;
                value->semantic_index=0;
                for(UINT j=0;j<count;++j)if(target->elements[j].sysval_semantic==value->sysval_semantic && target->elements[j].register_index<value->register_index)++value->semantic_index;
            }
        }
    }
    return VKD3D_OK;
}

static uint32_t register_observations(const struct vkd3d_shader_register *reg)
{
    return reg->idx[0].rel_addr != NULL || reg->idx[1].rel_addr != NULL ||
        reg->idx[1].offset != UINT32_MAX ? QL_SHADER_NATIVE_DECLARATION_INDIRECT : 0;
}

/* Reuse the pinned frontend for declaration discovery. This pass assigns no
 * bindings and compiles no instructions; the ordinary compiler still checks
 * every declaration and instruction against the resulting root projection. */
static int32_t declared_ranges_impl(const QL_SHADER_NATIVE_REQUEST *request,
    uint32_t capacity, void *output, uint32_t *count, uint32_t mode)
{
    struct vkd3d_shader_signature signature = {0};
    struct vkd3d_shader_instruction ins;
    struct vkd3d_shader_version version;
    const DWORD *position;
    uint32_t used = 0;
    int32_t status = VKD3D_OK;
    if (shader_is_dxil(request->tokens, (size_t)request->token_count * sizeof(uint32_t))) {
        uint32_t stage = QL_SHADER_STAGE_INVALID, major = 0, minor = 0;
        if (!ql_dx12_dxil_probe_bytes((const uint8_t *)request->tokens,
                (size_t)request->token_count * sizeof(uint32_t), &stage, &major, &minor)) {
            return VKD3D_ERROR_INVALID_ARGUMENT;
        }
        *count = 0;
        return VKD3D_OK;
    }
    void *parser = shader_sm4_init((const DWORD *)request->tokens,
        (size_t)request->token_count * sizeof(uint32_t), &signature);
    if (!parser) return VKD3D_ERROR_INVALID_ARGUMENT;
    shader_sm4_read_header(parser, &position, &version);
    const BOOL sm4_graphics = version.major == 4 && version.minor == 0 &&
        (version.type == VKD3D_SHADER_TYPE_VERTEX || version.type == VKD3D_SHADER_TYPE_PIXEL ||
         version.type == VKD3D_SHADER_TYPE_GEOMETRY);
    if (!sm4_graphics && (version.major != 5 || version.minor > 1)) status = VKD3D_ERROR_INVALID_ARGUMENT;
    while (status == VKD3D_OK && !shader_sm4_is_end(parser, &position)) {
        const struct vkd3d_shader_register *reg = NULL;
        uint32_t resource_class = 0, first = 0, space = 0;
        shader_sm4_read_instruction(parser, &position, &ins);
        switch (ins.handler_idx) {
        case VKD3DSIH_DCL_CONSTANT_BUFFER:
            reg = &ins.declaration.cb.src.reg;
            resource_class = 2; first = ins.declaration.cb.register_index;
            space = ins.declaration.cb.register_space; break;
        case VKD3DSIH_DCL: case VKD3DSIH_DCL_UAV_TYPED:
            reg = &ins.declaration.semantic.reg.reg;
            resource_class = ins.handler_idx == VKD3DSIH_DCL ? 3 : 4;
            first = ins.declaration.semantic.register_index;
            space = ins.declaration.semantic.register_space; break;
        case VKD3DSIH_DCL_RESOURCE_RAW: case VKD3DSIH_DCL_UAV_RAW:
            reg = &ins.declaration.raw_resource.dst.reg;
            resource_class = ins.handler_idx == VKD3DSIH_DCL_RESOURCE_RAW ? 3 : 4;
            first = ins.declaration.raw_resource.register_index;
            space = ins.declaration.raw_resource.register_space; break;
        case VKD3DSIH_DCL_RESOURCE_STRUCTURED: case VKD3DSIH_DCL_UAV_STRUCTURED:
            reg = &ins.declaration.structured_resource.reg.reg;
            resource_class = ins.handler_idx == VKD3DSIH_DCL_RESOURCE_STRUCTURED ? 3 : 4;
            first = ins.declaration.structured_resource.register_index;
            space = ins.declaration.structured_resource.register_space; break;
        case VKD3DSIH_DCL_SAMPLER:
            reg = &ins.declaration.sampler.src.reg;
            resource_class = 5; first = ins.declaration.sampler.register_index;
            space = ins.declaration.sampler.register_space; break;
        case VKD3DSIH_INVALID: status = VKD3D_ERROR_INVALID_ARGUMENT; break;
        default: break;
        }
        if (reg) {
            const uint32_t last = version.minor == 1 ? reg->idx[2].offset : first;
            if (last < first || reg->idx[0].rel_addr || reg->idx[1].rel_addr || reg->idx[2].rel_addr) {
                status = VKD3D_ERROR_INVALID_ARGUMENT; break;
            }
            const BOOL storage_srv = ins.handler_idx == VKD3DSIH_DCL_RESOURCE_RAW || ins.handler_idx == VKD3DSIH_DCL_RESOURCE_STRUCTURED;
            if ((mode == 0) || (mode == 1 && storage_srv) || (mode == 2 && resource_class == 3)) {
                if (used < capacity) {
                    QL_SHADER_NATIVE_DECLARED_RANGE range = {resource_class,space,first,last};
                    if (mode == 2) {
                        const struct vkd3d_shader_semantic *semantic = &ins.declaration.semantic;
                        uint32_t kind = storage_srv ? 1u : 0x10000u | (uint32_t)semantic->resource_type | ((uint32_t)semantic->resource_data_type << 8);
                        ((QL_SHADER_NATIVE_DECLARED_SRV *)output)[used] = (QL_SHADER_NATIVE_DECLARED_SRV){range,kind};
                    } else ((QL_SHADER_NATIVE_DECLARED_RANGE *)output)[used] = range;
                }
                ++used;
            }
        }
    }
    shader_sm4_free(parser);
    if (status == VKD3D_OK) *count = used;
    return status;
}

int32_t ql_shader_native_declared_ranges(const QL_SHADER_NATIVE_REQUEST *request,
    uint32_t capacity, QL_SHADER_NATIVE_DECLARED_RANGE *ranges, uint32_t *count)
{return declared_ranges_impl(request,capacity,ranges,count,0);}
int32_t ql_shader_native_declared_buffer_srv_ranges(const QL_SHADER_NATIVE_REQUEST *request,
    uint32_t capacity, QL_SHADER_NATIVE_DECLARED_RANGE *ranges, uint32_t *count)
{return declared_ranges_impl(request,capacity,ranges,count,1);}

int32_t ql_shader_native_declared_srv_types(const QL_SHADER_NATIVE_REQUEST *request,
    uint32_t capacity, QL_SHADER_NATIVE_DECLARED_SRV *ranges, uint32_t *count)
{return declared_ranges_impl(request,capacity,ranges,count,2);}

int32_t ql_shader_native_inspect(const QL_SHADER_NATIVE_REQUEST *request,
    struct ql_shader_metadata *metadata, void *context)
{
    return ql_shader_native_inspect_constants(request,NULL,metadata,context);
}
int32_t ql_shader_native_inspect_constants(const QL_SHADER_NATIVE_REQUEST *request,
    const QL_SHADER_NATIVE_CONSTANT_PLAN *constants,struct ql_shader_metadata *metadata,void *context)
{
    return inspect_native_resources(request,constants!=NULL,FALSE,metadata,context);
}
int32_t ql_shader_native_inspect_bindings(const QL_SHADER_NATIVE_REQUEST *request,const QL_SHADER_NATIVE_BINDING_PLAN *bindings,struct ql_shader_metadata *metadata,void *context)
{ uint32_t raw=0;if(bindings)for(uint32_t i=0;i<bindings->count;++i){if(bindings->bindings[i].kind==QL_SHADER_NATIVE_BINDING_SRV && !raw)raw=1;if(bindings->bindings[i].kind==QL_SHADER_NATIVE_BINDING_UAV)raw=2;}
 return inspect_native_resources(request,bindings!=NULL,raw,metadata,context); }
int32_t ql_shader_native_inspect_structured(const QL_SHADER_NATIVE_REQUEST *request,const QL_SHADER_NATIVE_BINDING_PLAN *bindings,struct ql_shader_metadata *metadata,void *context)
{(void)bindings;return inspect_native_resources(request,TRUE,3,metadata,context);}
extern int32_t ql_shader_native_pixel_arithmetic(const void *);
extern int32_t ql_shader_native_vertex_operations(const void *);
extern int32_t ql_shader_native_pixel_dot_products(const void *);
extern int32_t ql_shader_native_pixel_source_modifiers(const void *);
extern int32_t ql_shader_native_pixel_derivatives(const void *);
extern int32_t ql_shader_native_pixel_multi_output(const void *);
extern int32_t ql_shader_native_pixel_control_flow(const void *);
extern int32_t ql_shader_native_sampled(const void *);
extern int32_t ql_shader_native_srv_descriptor(const void *,uint32_t);
extern int32_t ql_shader_native_srv_descriptor_read(void *,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t);
extern int32_t ql_shader_native_image_shape(void *,uint32_t,uint32_t);
extern uint32_t ql_shader_native_declared_image_shape(const void *,uint32_t);
extern uint32_t ql_shader_native_lod_coordinates(void *,uint32_t);
extern int32_t ql_shader_native_image_comparison(void *,uint32_t);
extern int32_t ql_shader_native_sampler_mode(void *,uint32_t,uint32_t);
extern int32_t ql_shader_native_sampled_declaration(void *,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t);
extern int32_t ql_shader_native_sampled_access(void *,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t);
extern int32_t ql_shader_native_image_access(void *,uint32_t,uint32_t,uint32_t);
int32_t ql_shader_native_inspect_sampled(const QL_SHADER_NATIVE_REQUEST *request,const QL_SHADER_NATIVE_BINDING_PLAN *bindings,struct ql_shader_metadata *metadata,void *context)
{(void)bindings;return inspect_native_resources(request,TRUE,3,metadata,context);}


static BOOL native_sampling_operation(UINT operation)
{return operation==VKD3DSIH_RESINFO || operation==VKD3DSIH_LD || operation==VKD3DSIH_SAMPLE || operation==VKD3DSIH_SAMPLE_LOD || operation==VKD3DSIH_SAMPLE_B || operation==VKD3DSIH_SAMPLE_GRAD || operation==VKD3DSIH_LOD;}
static UINT native_sampling_sources(UINT operation)
{return operation==VKD3DSIH_LD || operation==VKD3DSIH_RESINFO?2:(operation==VKD3DSIH_SAMPLE || operation==VKD3DSIH_LOD)?3:operation==VKD3DSIH_SAMPLE_GRAD?5:4;}
static BOOL native_sample_annotations(const DWORD *,const DWORD *);
/* Official RAW/STRUCTURED annotations describe their dimension, optional
 * structured stride and four MIXED return lanes. They carry no texel offset. */
static BOOL native_buffer_annotations(const DWORD *begin,const DWORD *end,UINT operation)
{
    if(begin>=end)return FALSE;
    if(!(*begin&0x80000000u))return TRUE;
    const DWORD *p=begin+1;UINT seen=0;DWORD extension;
    do{
        if(p>=end)return FALSE;
        extension=*p++;const DWORD value=extension&0x7fffffffu;
        if(value==0x00199983u && !(seen&2))seen|=2;
        else if((value&0x3fu)==2u && !(seen&1)){
            const UINT dimension=(value>>6)&31u,stride=(value>>11)&4095u;
            if(value&~0x007fffffu || dimension!=(operation==VKD3DSIH_LD_RAW?11u:12u) || (operation==VKD3DSIH_LD_RAW?stride!=0:(!stride || stride%4 || stride>2048)))return FALSE;
            seen|=1;
        }else return FALSE;
    }while(extension&0x80000000u);
    return seen==3;
}

/* SDK10.0.28000.0 D3D12 tokenized operand layout. The upstream decoder
 * deliberately skips unknown extension bits; an exact raw walk prevents those
 * bits from becoming accepted when admitting NEG/ABS/ABSNEG. No raw opcode or
 * semantic is invented: counts/types/modifiers come from decoded instructions.
 */
static BOOL native_operand_indices(DWORD token,const DWORD **position,const DWORD *end,BOOL relative)
{
    const DWORD *p=*position;const UINT dimensions=(token>>20)&3u;
    for(UINT dimension=0;dimension<dimensions;++dimension){
        const UINT mode=(token>>(22+dimension*3))&7u;
        if(mode==0 || (relative && mode==3)){if(p>=end)return FALSE;++p;}
        else if(!relative || mode!=2)return FALSE;
        if(mode==2 || mode==3){
            if(p>=end)return FALSE;
            DWORD nested=*p++;
            if(nested&0x80000000u || !native_operand_indices(nested,&p,end,FALSE))return FALSE;
        }
    }
    if(((token>>12)&255u)==4u){const UINT components=token&3u;const UINT words=components==1?1:components==2?4:0;if(!words || (SIZE_T)(end-p)<words)return FALSE;p+=words;}
    *position=p;return TRUE;
}
static BOOL native_source_extensions(const struct vkd3d_shader_instruction *ins,
    const DWORD *begin,const DWORD *end,BOOL integer_alu)
{
    if(begin>=end || ins->dst_count!=1 || ins->src_count>5)return FALSE;
    const DWORD *p=begin+1;
    if(*begin&0x80000000u){
        if(native_sampling_operation(ins->handler_idx)?!native_sample_annotations(begin,end):((ins->handler_idx!=VKD3DSIH_LD_RAW && ins->handler_idx!=VKD3DSIH_LD_STRUCTURED) || !native_buffer_annotations(begin,end,ins->handler_idx)))return FALSE;
        DWORD extension;do{extension=*p++;}while(extension&0x80000000u);
    }
    for(UINT operand=0;operand<ins->dst_count+ins->src_count;++operand) {
        if(p>=end)return FALSE;
        const DWORD token=*p++;const BOOL source=operand>=ins->dst_count;
        const struct vkd3d_shader_src_param *src=source?&ins->src[operand-ins->dst_count]:NULL;
        if(token&0x80000000u) {
            if(!source || p>=end || (src->reg.data_type!=VKD3D_DATA_FLOAT && !(integer_alu && src->reg.data_type==VKD3D_DATA_INT && src->modifiers==VKD3DSPSM_NEG)) ||
                src->reg.modifier!=VKD3DSPRM_NONE || src->modifiers<VKD3DSPSM_NEG || src->modifiers>VKD3DSPSM_ABSNEG ||
                *p++!=(1u|((UINT)src->modifiers<<6)))return FALSE;
        } else if(source && src->modifiers!=VKD3DSPSM_NONE)return FALSE;
        if(!native_operand_indices(token,&p,end,source && src->reg.type==VKD3DSPR_CONSTBUFFER))return FALSE;
    }
    return p==end;
}


/* Dot reductions consume every vector lane even when their destination is x. */
static uint32_t native_source_mask(const struct vkd3d_shader_instruction *instruction,
    uint32_t destination_mask, BOOL dots, uint32_t source_index, UINT shape)
{
    /* Cube directions have three components. Array layers participate in
     * addresses, but never in LOD derivatives or explicit gradients. */
    const UINT dimension = shape & 15;
    const UINT spatial = dimension == 4 ? 3 : dimension;
    const UINT gradient = (1u << spatial) - 1;
    const UINT address = (1u << (spatial + !!(shape & 0x10))) - 1;
    switch (instruction->handler_idx) {
    case VKD3DSIH_IF: case VKD3DSIH_DISCARD: case VKD3DSIH_SWITCH:
    case VKD3DSIH_BREAKP: case VKD3DSIH_CONTINUEP: case VKD3DSIH_RETP:
    case VKD3DSIH_RESINFO:
        return 1;
    case VKD3DSIH_LOD:
        return source_index == 0 ? gradient : 1;
    case VKD3DSIH_LD:
        /* Texture loads take their mip from w. Buffer loads use only x. */
        return source_index == 0 && shape ? address | 8 : 1;
    case VKD3DSIH_LD2DMS: case VKD3DSIH_SAMPLE: case VKD3DSIH_SAMPLE_LOD:
    case VKD3DSIH_SAMPLE_B: case VKD3DSIH_SAMPLE_C: case VKD3DSIH_SAMPLE_C_LZ:
    case VKD3DSIH_GATHER4: case VKD3DSIH_GATHER4_C:
        return source_index == 0 ? address : 1;
    case VKD3DSIH_SAMPLE_GRAD:
        if (source_index == 3 || source_index == 4) return gradient;
        return source_index == 0 ? address : 1;
    case VKD3DSIH_GATHER4_PO: case VKD3DSIH_GATHER4_PO_C:
        if (source_index == 1) return gradient;
        return source_index == 0 ? address : 1;
    default:
        break;
    }
    if(dots)switch(instruction->handler_idx){case VKD3DSIH_DP2:return 3;case VKD3DSIH_DP3:return 7;case VKD3DSIH_DP4:return 15;default:break;}
    return destination_mask;
}


static BOOL native_uniform_index_shape(const struct vkd3d_shader_register *r,UINT temps,const UINT initialized[256]){
    if(r->idx[0].rel_addr || (r->idx[1].rel_addr && r->idx[2].rel_addr))return FALSE;
    const struct vkd3d_shader_src_param *relative=r->idx[2].rel_addr?r->idx[2].rel_addr:r->idx[1].rel_addr;
    if(!relative)return TRUE;
    const struct vkd3d_shader_register *index=&relative->reg;
    if(relative->modifiers || index->modifier!=VKD3DSPRM_NONE || index->lightning_extended_operand || index->idx[0].rel_addr || index->idx[1].rel_addr || index->idx[2].rel_addr || index->idx[1].offset!=UINT_MAX || index->idx[2].offset!=UINT_MAX || (index->data_type!=VKD3D_DATA_INT && index->data_type!=VKD3D_DATA_UINT))return FALSE;
    if(index->type==VKD3DSPR_TEMP)return index->idx[0].offset<temps && (initialized[index->idx[0].offset]&(1u<<(relative->swizzle&3)));
    return index->type==VKD3DSPR_INPUT && index->idx[0].offset<QL_SHADER_NATIVE_REGISTER_LIMIT;
}
/* Straight-line 32-bit pixel arithmetic has no additional memory classes or
 * control-flow/atomic/derivative capabilities. Decoded operands stay authoritative.
 * Existing resource proofs below still validate each actual static read span. */
static uint32_t pixel_arithmetic_shape(const struct vkd3d_shader_instruction *ins,
    uint32_t *temp_count, uint32_t initialized[256], BOOL math, BOOL saturation, BOOL stage_io, BOOL dots, BOOL source_extensions, BOOL derivatives, BOOL multi_output, BOOL vertex,BOOL integer_alu,BOOL sampled)
{
    if (ins->lightning_extended_instruction || ins->predicate || ins->coissue) return 1;
    if(vertex && (ins->handler_idx==VKD3DSIH_DCL_INPUT || ins->handler_idx==VKD3DSIH_DCL_INPUT_SGV || ins->handler_idx==VKD3DSIH_DCL_INPUT_SIV || ins->handler_idx==VKD3DSIH_DCL_OUTPUT || ins->handler_idx==VKD3DSIH_DCL_OUTPUT_SGV || ins->handler_idx==VKD3DSIH_DCL_OUTPUT_SIV)){
      const BOOL semantic=ins->handler_idx!=VKD3DSIH_DCL_INPUT && ins->handler_idx!=VKD3DSIH_DCL_OUTPUT;
      const struct vkd3d_shader_dst_param *decl=semantic?&ins->declaration.register_semantic.reg:&ins->declaration.dst;
      return ins->dst_count || ins->src_count || ins->flags || decl->reg.lightning_extended_operand;
    }
    if (stage_io && (ins->handler_idx==VKD3DSIH_DCL_INPUT_PS || ins->handler_idx==VKD3DSIH_DCL_INPUT_PS_SIV)) {
        // Sample interpolation needs an optional physical feature not enabled
        // by this bounded path. Flat/linear/centroid/noperspective need none.
        return ins->dst_count || ins->src_count || ins->flags<VKD3DSIM_CONSTANT || ins->flags>VKD3DSIM_LINEAR_NOPERSPECTIVE_CENTROID;
    }
    if(ins->flags & ~(ins->handler_idx==VKD3DSIH_DCL_GLOBAL_FLAGS ? VKD3DSGF_REFACTORING_ALLOWED : ins->handler_idx==VKD3DSIH_DCL_CONSTANT_BUFFER ? VKD3DSI_INDEXED_DYNAMIC : ins->handler_idx==VKD3DSIH_RESINFO ? VKD3DSI_RESINFO_MASK : 0u))return 1;
    uint32_t sources;
    switch (ins->handler_idx) {
        case VKD3DSIH_DCL_GLOBAL_FLAGS: case VKD3DSIH_DCL_CONSTANT_BUFFER:
        case VKD3DSIH_DCL_RESOURCE_RAW: case VKD3DSIH_DCL_RESOURCE_STRUCTURED:
        case VKD3DSIH_DCL_OUTPUT: case VKD3DSIH_RET:
            return ins->dst_count || ins->src_count;
        case VKD3DSIH_DCL_TEMPS:
            if (ins->dst_count || ins->src_count || ins->declaration.count > 256) return 1;
            *temp_count = ins->declaration.count;
            return 0;
        case VKD3DSIH_RESINFO:
            if(!sampled || ins->flags>VKD3DSI_RESINFO_UINT || vkd3d_shader_instruction_has_texel_offset(ins))return 1;
            sources=2;break;
        case VKD3DSIH_LOD:
            if(!sampled || vertex || vkd3d_shader_instruction_has_texel_offset(ins))return 1;
            sources=3;break;
        case VKD3DSIH_LD: case VKD3DSIH_SAMPLE: case VKD3DSIH_SAMPLE_LOD: case VKD3DSIH_SAMPLE_B: case VKD3DSIH_SAMPLE_GRAD:
            if(!sampled || (vertex && (ins->handler_idx==VKD3DSIH_SAMPLE || ins->handler_idx==VKD3DSIH_SAMPLE_B)))return 1;
            sources=native_sampling_sources(ins->handler_idx);break;
        case VKD3DSIH_MOV: case VKD3DSIH_ITOF: case VKD3DSIH_UTOF:
        case VKD3DSIH_FTOI: case VKD3DSIH_FTOU: sources=1;break;
        case VKD3DSIH_ADD: case VKD3DSIH_MUL: case VKD3DSIH_IADD:
        case VKD3DSIH_AND: case VKD3DSIH_OR: case VKD3DSIH_XOR:
        case VKD3DSIH_ISHL: case VKD3DSIH_USHR: case VKD3DSIH_LD_RAW: sources=2;break;
        case VKD3DSIH_MAD: case VKD3DSIH_LD_STRUCTURED: sources=3;break;
        case VKD3DSIH_BFREV:case VKD3DSIH_COUNTBITS:
        case VKD3DSIH_FIRSTBIT_HI:case VKD3DSIH_FIRSTBIT_SHI:case VKD3DSIH_FIRSTBIT_LO:
        case VKD3DSIH_INEG: case VKD3DSIH_NOT:
            if(!integer_alu)return 1;
            sources=1;break;
        case VKD3DSIH_BFI:
            if(!integer_alu)return 1;
            sources=4;break;
        case VKD3DSIH_UBFE:case VKD3DSIH_IBFE:
        case VKD3DSIH_IMAD: case VKD3DSIH_UMAD:
            if(!integer_alu)return 1;
            sources=3;break;
        case VKD3DSIH_IEQ:case VKD3DSIH_INE:case VKD3DSIH_ILT:case VKD3DSIH_IGE:case VKD3DSIH_ULT:case VKD3DSIH_UGE:
        case VKD3DSIH_ISHR: case VKD3DSIH_IMIN: case VKD3DSIH_IMAX:
        case VKD3DSIH_UMIN: case VKD3DSIH_UMAX:
            if(!integer_alu)return 1;
            sources=2;break;
        case VKD3DSIH_DP2:case VKD3DSIH_DP3:case VKD3DSIH_DP4:
            if(!dots)return 1;
            sources=2;break;
        case VKD3DSIH_DSX:case VKD3DSIH_DSX_FINE:case VKD3DSIH_DSX_COARSE:
        case VKD3DSIH_DSY:case VKD3DSIH_DSY_FINE:case VKD3DSIH_DSY_COARSE:
            if(!derivatives)return 1;
            sources=1;break;
        default:
            if(!math)return 1;
            switch(ins->handler_idx){
                case VKD3DSIH_MIN:case VKD3DSIH_MAX:case VKD3DSIH_DIV:
                case VKD3DSIH_LT:case VKD3DSIH_GE:case VKD3DSIH_EQ:case VKD3DSIH_NE:sources=2;break;
                case VKD3DSIH_RCP:case VKD3DSIH_RSQ:case VKD3DSIH_SQRT:case VKD3DSIH_FRC:
                case VKD3DSIH_EXP:case VKD3DSIH_LOG:
                case VKD3DSIH_ROUND_NE:case VKD3DSIH_ROUND_NI:
                case VKD3DSIH_ROUND_PI:case VKD3DSIH_ROUND_Z:sources=1;break;
                case VKD3DSIH_MOVC:sources=3;break;
                default:return 1;
            }
    }
    if (ins->dst_count!=1 || ins->src_count!=sources) return 1;
    const struct vkd3d_shader_dst_param *dst=&ins->dst[0];
    const struct vkd3d_shader_register *reg=&dst->reg;
    BOOL float_operation=FALSE;
    switch(ins->handler_idx){
        case VKD3DSIH_LD:case VKD3DSIH_SAMPLE:case VKD3DSIH_SAMPLE_LOD:case VKD3DSIH_SAMPLE_B:case VKD3DSIH_SAMPLE_GRAD:
        case VKD3DSIH_MOV:case VKD3DSIH_ADD:case VKD3DSIH_MUL:case VKD3DSIH_MAD:
        case VKD3DSIH_MIN:case VKD3DSIH_MAX:case VKD3DSIH_DIV:case VKD3DSIH_RCP:
        case VKD3DSIH_RSQ:case VKD3DSIH_SQRT:case VKD3DSIH_FRC:
        case VKD3DSIH_EXP:case VKD3DSIH_LOG:
        case VKD3DSIH_ROUND_NE:case VKD3DSIH_ROUND_NI:
        case VKD3DSIH_ROUND_PI:case VKD3DSIH_ROUND_Z:
        case VKD3DSIH_DP2:case VKD3DSIH_DP3:case VKD3DSIH_DP4:float_operation=TRUE;break;
        default:break;
    }
    const enum vkd3d_shader_register_type output_kind=vertex?VKD3DSPR_OUTPUT:VKD3DSPR_COLOROUT;
    const UINT allowed_modifiers=(saturation && float_operation && reg->data_type==VKD3D_DATA_FLOAT)?VKD3DSPDM_SATURATE:0;
    if (!dst->write_mask || dst->write_mask & ~15u || (dst->modifiers & ~allowed_modifiers) ||
        reg->modifier!=VKD3DSPRM_NONE || reg->lightning_extended_operand ||
        reg->idx[0].rel_addr || reg->idx[1].rel_addr || reg->idx[2].rel_addr ||
        reg->idx[1].offset!=UINT32_MAX || reg->idx[2].offset!=UINT32_MAX ||
        (reg->type!=VKD3DSPR_TEMP && reg->type!=output_kind) ||
        (reg->type==VKD3DSPR_TEMP && reg->idx[0].offset>=*temp_count) ||
        (reg->type==output_kind && (vertex?reg->idx[0].offset>=QL_SHADER_NATIVE_REGISTER_LIMIT:multi_output?reg->idx[0].offset>=8:reg->idx[0].offset!=QL_SHADER_NATIVE_PIXEL_COLOR_REGISTER))) return 1;
    for (uint32_t i=0;i<sources;++i) {
        const struct vkd3d_shader_src_param *src=&ins->src[i];const struct vkd3d_shader_register *s=&src->reg;
        if (((src->modifiers || s->lightning_extended_operand) && !source_extensions) || s->modifier!=VKD3DSPRM_NONE ||
            s->idx[0].rel_addr || (s->type!=VKD3DSPR_CONSTBUFFER && (s->idx[1].rel_addr || s->idx[2].rel_addr))) return 1;
        if(s->type==VKD3DSPR_CONSTBUFFER && !native_uniform_index_shape(s,*temp_count,initialized))return 1;
        if (s->type==VKD3DSPR_TEMP) {
            if (s->idx[0].offset>=*temp_count || s->idx[1].offset!=UINT32_MAX || s->idx[2].offset!=UINT32_MAX) return 1;
            uint32_t read_mask=0;
            for(uint32_t lane=0;lane<4;++lane)if(native_source_mask(ins,dst->write_mask,dots,i,2)&(1u<<lane))read_mask|=1u<<((src->swizzle>>(lane*2))&3u);
            if ((initialized[s->idx[0].offset]&read_mask)!=read_mask) return 1;
        } else if (s->type==VKD3DSPR_IMMCONST) {
            if(s->immconst_type!=VKD3D_IMMCONST_SCALAR && s->immconst_type!=VKD3D_IMMCONST_VEC4)return 1;
        } else if (stage_io && s->type==VKD3DSPR_INPUT) {
            if(s->idx[0].offset>=QL_SHADER_NATIVE_REGISTER_LIMIT || s->idx[1].offset!=UINT32_MAX || s->idx[2].offset!=UINT32_MAX)return 1;
        } else if (sampled && native_sampling_operation(ins->handler_idx) &&
            ((i==1 && s->type==VKD3DSPR_RESOURCE) || (i==2 && s->type==VKD3DSPR_SAMPLER))) {
            // Register ownership is checked against the sampled binding plan below.
        } else if (s->type==VKD3DSPR_CONSTBUFFER) {
            // Exact declaration/register/space/vector proof is performed below.
        } else if (s->type==VKD3DSPR_RESOURCE) {
            if (!((ins->handler_idx==VKD3DSIH_LD_RAW && i==1) ||
                (ins->handler_idx==VKD3DSIH_LD_STRUCTURED && i==2))) return 1;
        } else return 1;
    }
    if(reg->type==VKD3DSPR_TEMP)initialized[reg->idx[0].offset]|=dst->write_mask;
    return 0;
}

/* Definite assignment at structured merges. Both arms start from the same
 * entry state; only their intersection may escape ENDIF. Dynamic conditions
 * read exactly one actual source lane, including real input/root footprints. */
#define QL_PIXEL_FLOW_LIMIT 16u
struct pixel_flow_frame { uint32_t entry[256],then_initialized[256];BOOL has_else; };
static uint32_t pixel_condition_shape(const struct vkd3d_shader_instruction *ins,uint32_t temps,const uint32_t initialized[256])
{
    if(ins->lightning_extended_instruction || ins->predicate || ins->coissue || ins->dst_count || ins->src_count!=1 ||
        (ins->flags!=VKD3D_SHADER_CONDITIONAL_OP_NZ && ins->flags!=VKD3D_SHADER_CONDITIONAL_OP_Z))return 1;
    const struct vkd3d_shader_src_param *src=&ins->src[0];const struct vkd3d_shader_register *r=&src->reg;
    if(r->data_type!=VKD3D_DATA_UINT || r->lightning_extended_operand || r->modifier!=VKD3DSPRM_NONE || src->modifiers || r->idx[0].rel_addr || r->idx[1].rel_addr || r->idx[2].rel_addr)return 1;
    switch(r->type) {
        case VKD3DSPR_TEMP:return r->idx[0].offset>=temps || r->idx[1].offset!=UINT32_MAX || r->idx[2].offset!=UINT32_MAX || !(initialized[r->idx[0].offset]&(1u<<(src->swizzle&3)));
        case VKD3DSPR_INPUT:return r->idx[0].offset>=QL_SHADER_NATIVE_REGISTER_LIMIT || r->idx[1].offset!=UINT32_MAX || r->idx[2].offset!=UINT32_MAX;
        case VKD3DSPR_IMMCONST:return r->immconst_type!=VKD3D_IMMCONST_SCALAR && r->immconst_type!=VKD3D_IMMCONST_VEC4;
        case VKD3DSPR_CONSTBUFFER:return 0; // Existing exact declaration and static read proof remains mandatory below.
        default:return 1;
    }
}
static uint32_t pixel_flow_shape(const struct vkd3d_shader_instruction *ins,uint32_t temps,uint32_t initialized[256],struct pixel_flow_frame frames[QL_PIXEL_FLOW_LIMIT],uint32_t *depth,const DWORD *begin,const DWORD *end)
{
    if(begin>=end || (*begin&~(0x7f0007ffu|(ins->handler_idx==VKD3DSIH_IF?0x00040000u:0u))))return 1;
    if(ins->handler_idx==VKD3DSIH_IF) {
        if(*depth>=QL_PIXEL_FLOW_LIMIT || pixel_condition_shape(ins,temps,initialized))return 1;
        struct pixel_flow_frame *frame=&frames[(*depth)++];memcpy(frame->entry,initialized,sizeof(frame->entry));frame->has_else=FALSE;return 0;
    }
    if(end-begin!=1 || ins->flags || ins->src_count || ins->dst_count || ins->lightning_extended_instruction || ins->predicate || ins->coissue || !*depth)return 1;
    struct pixel_flow_frame *frame=&frames[*depth-1];
    if(ins->handler_idx==VKD3DSIH_ELSE) {
        if(frame->has_else)return 1;
        memcpy(frame->then_initialized,initialized,sizeof(frame->then_initialized));memcpy(initialized,frame->entry,sizeof(frame->entry));frame->has_else=TRUE;
    } else {
        const uint32_t *other=frame->has_else?frame->then_initialized:frame->entry;
        for(uint32_t i=0;i<256;++i){initialized[i]&=other[i];}
        --*depth;
    }
    return 0;
}

/* SM5 indexable sample annotations specify Texture2D and four FLOAT
 * return components. The declaration proof still checks the actual resource.
 * Constant 2D texel offsets use the official signed four-bit X/Y fields.
 * Unknown extensions and offsets on the absent Z dimension are rejected. */
static BOOL native_sample_annotations(const DWORD *begin,const DWORD *end)
{
    if(begin>=end)return FALSE;
    if(!(*begin&0x80000000u))return TRUE;
    const DWORD *p=begin+1;UINT seen=0;DWORD extension;
    do {
        if(p>=end)return FALSE;
        extension=*p++;
        const DWORD value=extension&0x7fffffffu;
        if(value==0x000000c2u && !(seen&1))seen|=1;
        else if(value==0x00155543u && !(seen&2))seen|=2;
        else if((value&0x3fu)==1u && !(value&~(1u|(0xfu<<9)|(0xfu<<13))) && !(seen&4))seen|=4;
        else return FALSE;
    }while(extension&0x80000000u);
    return (seen&3)==0 || (seen&3)==3;
}
static int32_t inspect_native_resources(const QL_SHADER_NATIVE_REQUEST *request,BOOL resources,uint32_t raw_buffers,struct ql_shader_metadata *metadata,void *context)
{
    struct vkd3d_shader_signature_element inputs[QL_SHADER_NATIVE_SIGNATURE_LIMIT];
    struct vkd3d_shader_signature_element outputs[QL_SHADER_NATIVE_SIGNATURE_LIMIT],patches[QL_SHADER_NATIVE_SIGNATURE_LIMIT];
    struct vkd3d_shader_desc desc;
    struct vkd3d_shader_instruction instruction;
    struct vkd3d_shader_version version;
    const DWORD *position;
    void *parser;
    uint32_t arithmetic_temps=0, arithmetic_initialized[256]={0};
    struct pixel_flow_frame flow_frames[QL_PIXEL_FLOW_LIMIT];uint32_t flow_depth=0;
    const BOOL pixel_flow=ql_shader_native_pixel_control_flow(context)!=0;
    const BOOL sampled=ql_shader_native_sampled(context)!=0;
    if (shader_is_dxil(request->tokens, (size_t)request->token_count * sizeof(*request->tokens))) {
        uint32_t stage = QL_SHADER_STAGE_INVALID, major = 0, minor = 0;
        if (!ql_dx12_dxil_probe_bytes((const uint8_t *)request->tokens,
                (size_t)request->token_count * sizeof(*request->tokens), &stage, &major, &minor)) {
            return VKD3D_ERROR_INVALID_ARGUMENT;
        }
        metadata->stage = stage;
        metadata->major = major;
        metadata->minor = minor;
        metadata->restricted = stage != request->stage;
        return VKD3D_OK;
    }
    int status = make_desc(request, inputs, outputs, patches,&desc,ql_shader_native_stage_io(context));

    if (status < 0) {
        return status;
    }

    status = sampled ? ql_shader_inspect_desc_sampled(&desc,metadata) : pixel_flow && ql_shader_native_vertex_operations(context)?ql_shader_inspect_desc_vertex_flow(&desc,metadata):pixel_flow ? ql_shader_inspect_desc_pixel_flow(&desc,metadata) : ql_shader_native_pixel_arithmetic(context)>1 ? ql_shader_inspect_desc_pixel_math(&desc,metadata) : raw_buffers==3 ? ql_shader_inspect_desc_structured(&desc,metadata) : raw_buffers==2 ? ql_shader_inspect_desc_storage_buffers(&desc,metadata) : raw_buffers ? ql_shader_inspect_desc_root_buffers(&desc,metadata) : resources ? ql_shader_inspect_desc_constants(&desc,metadata) : ql_shader_inspect_desc(&desc,metadata);

    if (status < 0) {
        return status;
    }

    parser = shader_sm4_init(desc.byte_code, desc.byte_code_size, &desc.output_signature);

    if (parser == NULL) {
        return VKD3D_ERROR_INVALID_ARGUMENT;
    }

    shader_sm4_read_header(parser, &position, &version);

    while (!shader_sm4_is_end(parser, &position)) {
        const struct vkd3d_shader_dst_param *declaration = NULL;
        uint32_t system_value = VKD3D_SIV_NONE;
        uint32_t observations = 0;

        const DWORD *instruction_begin=position;
        shader_sm4_read_instruction(parser, &position, &instruction);
        if(sampled && native_sampling_operation(instruction.handler_idx)
            && native_sample_annotations(instruction_begin,position))
            instruction.lightning_extended_instruction=FALSE;
        if((instruction.handler_idx==VKD3DSIH_LD_RAW || instruction.handler_idx==VKD3DSIH_LD_STRUCTURED) && native_buffer_annotations(instruction_begin,position,instruction.handler_idx))instruction.lightning_extended_instruction=FALSE;
        const BOOL source_extensions=ql_shader_native_pixel_source_modifiers(context) &&
            native_source_extensions(&instruction,instruction_begin,position,pixel_flow);

        if(sampled && (instruction.handler_idx==VKD3DSIH_DCL || instruction.handler_idx==VKD3DSIH_DCL_SAMPLER)) {
            const BOOL sampler=instruction.handler_idx==VKD3DSIH_DCL_SAMPLER;
            const struct vkd3d_shader_register *reg=sampler?&instruction.declaration.sampler.src.reg:&instruction.declaration.semantic.reg.reg;
            const UINT index=sampler?instruction.declaration.sampler.register_index:instruction.declaration.semantic.register_index;
            const UINT space=sampler?instruction.declaration.sampler.register_space:instruction.declaration.semantic.register_space;
            UINT invalid=instruction.flags || instruction.dst_count>(sampler?0u:1u) || instruction.src_count ||
                instruction.lightning_extended_instruction || instruction.predicate || instruction.coissue ||
                reg->type!=(sampler?VKD3DSPR_SAMPLER:VKD3DSPR_RESOURCE) ||
                reg->lightning_extended_operand || reg->modifier!=VKD3DSPRM_NONE ||
                reg->idx[0].rel_addr || reg->idx[1].rel_addr || reg->idx[2].rel_addr;
            if(!sampler)invalid|=instruction.declaration.semantic.resource_type!=VKD3D_SHADER_RESOURCE_TEXTURE_2D ||
                instruction.declaration.semantic.resource_data_type!=VKD3D_DATA_FLOAT;
            else invalid|=instruction.declaration.sampler.src.modifiers;
            if(version.minor==1)invalid|=reg->idx[1].offset!=index || reg->idx[2].offset!=index;
            else invalid|=reg->idx[1].offset!=UINT_MAX || reg->idx[2].offset!=UINT_MAX;
            if(!ql_shader_native_sampled_declaration(context,sampler,reg->idx[0].offset,index,space,invalid))metadata->restricted=1;
        }
        if(sampled && native_sampling_operation(instruction.handler_idx)) {
            UINT invalid=(instruction.flags && instruction.handler_idx!=VKD3DSIH_RESINFO) || instruction.dst_count!=1 ||
                instruction.src_count!=native_sampling_sources(instruction.handler_idx) ||
                instruction.lightning_extended_instruction || instruction.predicate || instruction.coissue;
            if((instruction.handler_idx==VKD3DSIH_LD || instruction.handler_idx==VKD3DSIH_RESINFO) && instruction.src_count==2) {
                const struct vkd3d_shader_register *image=&instruction.src[1].reg;
                invalid|=image->type!=VKD3DSPR_RESOURCE || image->lightning_extended_operand || image->modifier!=VKD3DSPRM_NONE || instruction.src[1].modifiers || image->idx[0].rel_addr || image->idx[1].rel_addr || image->idx[2].rel_addr || image->idx[2].offset!=UINT_MAX;
                const UINT image_index=version.minor==1?image->idx[1].offset:image->idx[0].offset;
                if(version.minor==0)invalid|=image->idx[1].offset!=UINT_MAX;
                if(!ql_shader_native_image_access(context,image->idx[0].offset,image_index,invalid))metadata->restricted=1;
            } else if(instruction.src_count>=3) {
                const struct vkd3d_shader_register *image=&instruction.src[1].reg,*sampler=&instruction.src[2].reg;
                invalid|=image->type!=VKD3DSPR_RESOURCE || sampler->type!=VKD3DSPR_SAMPLER ||
                    image->lightning_extended_operand || sampler->lightning_extended_operand ||
                    image->modifier!=VKD3DSPRM_NONE || sampler->modifier!=VKD3DSPRM_NONE ||
                    instruction.src[1].modifiers || instruction.src[2].modifiers ||
                    image->idx[0].rel_addr || image->idx[1].rel_addr || image->idx[2].rel_addr ||
                    sampler->idx[0].rel_addr || sampler->idx[1].rel_addr || sampler->idx[2].rel_addr ||
                    image->idx[2].offset!=UINT_MAX || sampler->idx[2].offset!=UINT_MAX;
                UINT image_index=version.minor==1?image->idx[1].offset:image->idx[0].offset;
                UINT sampler_index=version.minor==1?sampler->idx[1].offset:sampler->idx[0].offset;
                if(version.minor==0)invalid|=image->idx[1].offset!=UINT_MAX || sampler->idx[1].offset!=UINT_MAX;
                if(!ql_shader_native_sampled_access(context,image->idx[0].offset,image_index,
                    sampler->idx[0].offset,sampler_index,invalid))metadata->restricted=1;
                if(instruction.handler_idx==VKD3DSIH_LOD &&
                    !ql_shader_native_lod_coordinates(context,image->idx[0].offset))metadata->restricted=1;
            } else metadata->restricted=1;
        }
        if(instruction.handler_idx==VKD3DSIH_DCL_CONSTANT_BUFFER) {
            const struct vkd3d_shader_constant_buffer *cb=&instruction.declaration.cb;const struct vkd3d_shader_register *reg=&cb->src.reg;
            uint32_t invalid=!resources || (instruction.flags&~VKD3DSI_INDEXED_DYNAMIC) || instruction.dst_count || instruction.src_count || instruction.lightning_extended_instruction || instruction.predicate || instruction.coissue ||
                reg->type!=VKD3DSPR_CONSTBUFFER || reg->lightning_extended_operand || reg->modifier!=VKD3DSPRM_NONE || cb->src.modifiers ||
                reg->idx[0].rel_addr || reg->idx[1].rel_addr || reg->idx[2].rel_addr;
            if(version.minor==1) invalid|=reg->idx[1].offset!=cb->register_index || reg->idx[2].offset!=cb->register_index;
            else invalid|=reg->idx[1].offset!=cb->size || reg->idx[2].offset!=UINT32_MAX;
            if(!ql_shader_native_constant_declaration(context,reg->idx[0].offset,cb->register_index,cb->register_space,cb->size,invalid|((instruction.flags&VKD3DSI_INDEXED_DYNAMIC)?2u:0u)))metadata->restricted=1;
        }
        if(instruction.handler_idx==VKD3DSIH_DCL_RESOURCE_RAW) {
            const struct vkd3d_shader_raw_resource *decl=&instruction.declaration.raw_resource;
            const struct vkd3d_shader_register *reg=&decl->dst.reg;
            uint32_t invalid=!raw_buffers || instruction.flags || instruction.dst_count || instruction.src_count || instruction.lightning_extended_instruction || instruction.predicate || instruction.coissue ||
                reg->type!=VKD3DSPR_RESOURCE || reg->lightning_extended_operand || reg->modifier!=VKD3DSPRM_NONE ||
                reg->idx[0].rel_addr || reg->idx[1].rel_addr || reg->idx[2].rel_addr;
            if(version.minor==1)invalid|=reg->idx[1].offset!=decl->register_index || reg->idx[2].offset!=decl->register_index;
            else invalid|=reg->idx[1].offset!=UINT32_MAX || reg->idx[2].offset!=UINT32_MAX;
            if(!ql_shader_native_srv_declaration(context,reg->idx[0].offset,decl->register_index,decl->register_space,invalid))metadata->restricted=1;
        }
        if(instruction.handler_idx==VKD3DSIH_LD_RAW) {
            uint32_t invalid=!raw_buffers || instruction.flags || instruction.dst_count!=1 || instruction.src_count!=2 || instruction.lightning_extended_instruction || instruction.predicate || instruction.coissue;
            if(instruction.dst_count==1 && instruction.src_count==2){const struct vkd3d_shader_src_param *address=&instruction.src[0],*resource=&instruction.src[1];
                const struct vkd3d_shader_register *reg=&resource->reg;const struct vkd3d_shader_dst_param *dst=&instruction.dst[0];
                const BOOL descriptor=ql_shader_native_srv_descriptor(context,reg->idx[0].offset)!=0;
                invalid|=(!descriptor && (address->reg.type!=VKD3DSPR_IMMCONST || address->reg.immconst_type!=VKD3D_IMMCONST_SCALAR)) || address->reg.lightning_extended_operand || address->reg.modifier!=VKD3DSPRM_NONE || address->modifiers ||
                    reg->type!=VKD3DSPR_RESOURCE || reg->lightning_extended_operand || reg->modifier!=VKD3DSPRM_NONE || resource->modifiers || reg->idx[0].rel_addr || reg->idx[1].rel_addr || reg->idx[2].rel_addr ||
                    dst->reg.lightning_extended_operand || dst->reg.modifier!=VKD3DSPRM_NONE || dst->modifiers;
                const uint32_t id=reg->idx[0].offset,resource_index=version.minor==1?reg->idx[1].offset:id;
                invalid|=reg->idx[2].offset!=UINT32_MAX || (version.minor==0 && reg->idx[1].offset!=UINT32_MAX);
                if(!(descriptor?ql_shader_native_srv_descriptor_read(context,id,resource_index,resource->swizzle,dst->write_mask,invalid):ql_shader_native_srv_read(context,id,resource_index,address->reg.immconst_uint[0],resource->swizzle,dst->write_mask,invalid)))metadata->restricted=1;
            }else metadata->restricted=1;
        }
        if(instruction.handler_idx==VKD3DSIH_DCL_UAV_RAW) {
            const struct vkd3d_shader_raw_resource *decl=&instruction.declaration.raw_resource;const struct vkd3d_shader_register *reg=&decl->dst.reg;
            uint32_t invalid=raw_buffers<2 || request->stage!=QL_SHADER_STAGE_COMPUTE || instruction.flags || instruction.dst_count || instruction.src_count || instruction.lightning_extended_instruction || instruction.predicate || instruction.coissue ||
                reg->type!=VKD3DSPR_UAV || reg->lightning_extended_operand || reg->modifier!=VKD3DSPRM_NONE || reg->idx[0].rel_addr || reg->idx[1].rel_addr || reg->idx[2].rel_addr;
            if(version.minor==1)invalid|=reg->idx[1].offset!=decl->register_index || reg->idx[2].offset!=decl->register_index;
            else invalid|=reg->idx[1].offset!=UINT32_MAX || reg->idx[2].offset!=UINT32_MAX;
            if(!ql_shader_native_uav_declaration(context,reg->idx[0].offset,decl->register_index,decl->register_space,invalid))metadata->restricted=1;
        }
        if(instruction.handler_idx==VKD3DSIH_STORE_RAW) {
            uint32_t invalid=raw_buffers<2 || request->stage!=QL_SHADER_STAGE_COMPUTE || instruction.flags || instruction.dst_count!=1 || instruction.src_count!=2 || instruction.lightning_extended_instruction || instruction.predicate || instruction.coissue;
            if(instruction.dst_count==1 && instruction.src_count==2){const struct vkd3d_shader_src_param *address=&instruction.src[0],*value=&instruction.src[1];const struct vkd3d_shader_dst_param *dst=&instruction.dst[0];const struct vkd3d_shader_register *reg=&dst->reg;
                invalid|=address->reg.type!=VKD3DSPR_IMMCONST || address->reg.immconst_type!=VKD3D_IMMCONST_SCALAR || address->reg.lightning_extended_operand || address->reg.modifier!=VKD3DSPRM_NONE || address->modifiers ||
                    value->reg.type!=VKD3DSPR_IMMCONST || value->reg.immconst_type!=VKD3D_IMMCONST_VEC4 || value->reg.lightning_extended_operand || value->reg.modifier!=VKD3DSPRM_NONE || value->modifiers ||
                    reg->type!=VKD3DSPR_UAV || reg->lightning_extended_operand || reg->modifier!=VKD3DSPRM_NONE || dst->modifiers || reg->idx[0].rel_addr || reg->idx[1].rel_addr || reg->idx[2].rel_addr;
                const uint32_t id=reg->idx[0].offset,index=version.minor==1?reg->idx[1].offset:id;
                invalid|=reg->idx[2].offset!=UINT32_MAX || (version.minor==0 && reg->idx[1].offset!=UINT32_MAX);
                if(!ql_shader_native_uav_store(context,id,index,address->reg.immconst_uint[0],dst->write_mask,invalid))metadata->restricted=1;
            }else metadata->restricted=1;
        }
        if(instruction.handler_idx==VKD3DSIH_DCL_RESOURCE_STRUCTURED || instruction.handler_idx==VKD3DSIH_DCL_UAV_STRUCTURED){
            const uint32_t uav=instruction.handler_idx==VKD3DSIH_DCL_UAV_STRUCTURED;
            const struct vkd3d_shader_structured_resource *decl=&instruction.declaration.structured_resource;const struct vkd3d_shader_register *reg=&decl->reg.reg;
            uint32_t invalid=raw_buffers!=3 || instruction.flags || instruction.dst_count || instruction.src_count || instruction.lightning_extended_instruction || instruction.predicate || instruction.coissue ||
                reg->type!=(uav?VKD3DSPR_UAV:VKD3DSPR_RESOURCE) || reg->lightning_extended_operand || reg->modifier!=VKD3DSPRM_NONE || reg->idx[0].rel_addr || reg->idx[1].rel_addr || reg->idx[2].rel_addr;
            if(version.minor==1)invalid|=reg->idx[1].offset!=decl->register_index || reg->idx[2].offset!=decl->register_index;
            else invalid|=reg->idx[1].offset!=UINT32_MAX || reg->idx[2].offset!=UINT32_MAX;
            if(!ql_shader_native_structured_declaration(context,uav,reg->idx[0].offset,decl->register_index,decl->register_space,decl->byte_stride,invalid))metadata->restricted=1;
        }
        if(instruction.handler_idx==VKD3DSIH_LD_STRUCTURED || instruction.handler_idx==VKD3DSIH_STORE_STRUCTURED){
            const uint32_t uav=instruction.handler_idx==VKD3DSIH_STORE_STRUCTURED;
            uint32_t invalid=raw_buffers!=3 || instruction.flags || instruction.dst_count!=1 || instruction.src_count!=3 || instruction.lightning_extended_instruction || instruction.predicate || instruction.coissue;
            if(instruction.dst_count==1 && instruction.src_count==3){
                const struct vkd3d_shader_src_param *resource=&instruction.src[2];const struct vkd3d_shader_dst_param *dst=&instruction.dst[0];const struct vkd3d_shader_register *reg=uav?&dst->reg:&resource->reg;
                const BOOL descriptor=!uav && ql_shader_native_srv_descriptor(context,reg->idx[0].offset)!=0;
                const uint32_t element=descriptor?0:structured_immediate(&instruction.src[0],&invalid),offset=descriptor?0:structured_immediate(&instruction.src[1],&invalid);
                invalid|=reg->type!=(uav?VKD3DSPR_UAV:VKD3DSPR_RESOURCE) || reg->lightning_extended_operand || reg->modifier!=VKD3DSPRM_NONE || reg->idx[0].rel_addr || reg->idx[1].rel_addr || reg->idx[2].rel_addr || dst->reg.lightning_extended_operand || dst->reg.modifier!=VKD3DSPRM_NONE || dst->modifiers;
                if(uav){(void)structured_immediate(resource,&invalid);}else invalid|=resource->modifiers;
                const uint32_t id=reg->idx[0].offset,index=version.minor==1?reg->idx[1].offset:id;
                invalid|=reg->idx[2].offset!=UINT32_MAX || (version.minor==0 && reg->idx[1].offset!=UINT32_MAX);
                if(!(descriptor?ql_shader_native_srv_descriptor_read(context,id,index,resource->swizzle,dst->write_mask,invalid):ql_shader_native_structured_access(context,uav,id,index,element,offset,resource->swizzle,dst->write_mask,invalid)))metadata->restricted=1;
            }else metadata->restricted=1;
        }
        if (request->stage == QL_SHADER_STAGE_PIXEL || ql_shader_native_vertex_operations(context)) {
            uint32_t pixel_observations = instruction.lightning_extended_instruction ||
                instruction.predicate || instruction.coissue ||
                (vkd3d_shader_instruction_has_texel_offset(&instruction) && !(sampled && native_sampling_operation(instruction.handler_idx)));

            if(sampled && (instruction.handler_idx==VKD3DSIH_DCL || instruction.handler_idx==VKD3DSIH_DCL_SAMPLER)) {
                // Typed declaration facts have already been checked against the copied plan.
            } else if (pixel_flow && instruction.handler_idx == VKD3DSIH_DISCARD) {
                pixel_observations |= request->stage != QL_SHADER_STAGE_PIXEL ||
                    instruction_begin >= position || (*instruction_begin & ~0x7f0407ffu) ||
                    pixel_condition_shape(&instruction,arithmetic_temps,arithmetic_initialized);
            } else if(pixel_flow && (instruction.handler_idx==VKD3DSIH_IF || instruction.handler_idx==VKD3DSIH_ELSE || instruction.handler_idx==VKD3DSIH_ENDIF)) {
                pixel_observations|=pixel_flow_shape(&instruction,arithmetic_temps,arithmetic_initialized,flow_frames,&flow_depth,instruction_begin,position);
            } else if (ql_shader_native_pixel_arithmetic(context)) {
                pixel_observations |= pixel_arithmetic_shape(&instruction,&arithmetic_temps,arithmetic_initialized,ql_shader_native_pixel_arithmetic(context)>1,ql_shader_native_pixel_arithmetic(context)>2,ql_shader_native_stage_io(context),ql_shader_native_pixel_dot_products(context),source_extensions,ql_shader_native_pixel_derivatives(context),ql_shader_native_pixel_multi_output(context),ql_shader_native_vertex_operations(context),pixel_flow,sampled);
            } else switch (instruction.handler_idx) {
                case VKD3DSIH_DCL_GLOBAL_FLAGS:
                    pixel_observations |= instruction.flags & ~VKD3DSGF_REFACTORING_ALLOWED;
                    pixel_observations |= instruction.dst_count || instruction.src_count;
                    break;
                case VKD3DSIH_DCL_CONSTANT_BUFFER:
                    pixel_observations|=!resources;break;
                case VKD3DSIH_DCL_RESOURCE_RAW:
                    pixel_observations|=!raw_buffers;break;
                case VKD3DSIH_DCL_RESOURCE_STRUCTURED:
                    pixel_observations|=raw_buffers!=3;break;
                case VKD3DSIH_LD_STRUCTURED:
                    pixel_observations|=raw_buffers!=3 || instruction.flags || instruction.dst_count!=1 || instruction.src_count!=3;
                    if(instruction.dst_count==1){const struct vkd3d_shader_dst_param *dst=&instruction.dst[0];pixel_observations|=dst->reg.type!=VKD3DSPR_COLOROUT || dst->reg.idx[0].offset!=QL_SHADER_NATIVE_PIXEL_COLOR_REGISTER || dst->write_mask!=15 || register_observations(&dst->reg);}
                    break;
                case VKD3DSIH_LD_RAW:
                    pixel_observations|=!raw_buffers || instruction.flags || instruction.dst_count!=1 || instruction.src_count!=2;
                    if(instruction.dst_count==1){const struct vkd3d_shader_dst_param *dst=&instruction.dst[0];
                        pixel_observations|=dst->reg.type!=VKD3DSPR_COLOROUT || dst->reg.idx[0].offset!=QL_SHADER_NATIVE_PIXEL_COLOR_REGISTER || dst->write_mask!=15 || register_observations(&dst->reg);}
                    break;
                case VKD3DSIH_DCL_OUTPUT:
                    pixel_observations |= instruction.declaration.dst.reg.lightning_extended_operand;
                    pixel_observations |= instruction.flags || instruction.dst_count ||
                        instruction.src_count;
                    break;
                case VKD3DSIH_MOV:
                    pixel_observations |= instruction.flags || instruction.dst_count != 1 ||
                        instruction.src_count != 1;
                    if (instruction.dst_count == 1 && instruction.src_count == 1) {
                        const struct vkd3d_shader_dst_param *dst = &instruction.dst[0];
                        const struct vkd3d_shader_src_param *src = &instruction.src[0];

                        pixel_observations |= dst->reg.lightning_extended_operand ||
                            src->reg.lightning_extended_operand || dst->reg.type != VKD3DSPR_COLOROUT ||
                            dst->reg.idx[0].offset != QL_SHADER_NATIVE_PIXEL_COLOR_REGISTER ||
                            dst->write_mask != QL_SHADER_NATIVE_MASK_VECTOR4 || dst->modifiers ||
                            dst->reg.modifier != VKD3DSPRM_NONE || register_observations(&dst->reg) ||
                            (src->reg.type!=VKD3DSPR_IMMCONST && !(resources && src->reg.type==VKD3DSPR_CONSTBUFFER)) || src->modifiers ||
                            src->reg.modifier != VKD3DSPRM_NONE ||
                            (src->reg.type==VKD3DSPR_IMMCONST && src->reg.immconst_type != VKD3D_IMMCONST_VEC4) ||
                            src->reg.idx[0].rel_addr || src->reg.idx[1].rel_addr ||
                            src->reg.data_type != VKD3D_DATA_FLOAT;
                    }
                    break;
                case VKD3DSIH_RET:
                    pixel_observations |= instruction.flags || instruction.dst_count ||
                        instruction.src_count;
                    break;
                default:
                    pixel_observations = 1;
                    break;
            }
            if (!ql_shader_native_admit_pixel_instruction(context, instruction.handler_idx, pixel_observations)) {
                metadata->restricted = 1;
            }
        }

        switch (instruction.handler_idx) {
            case VKD3DSIH_DCL_INPUT: case VKD3DSIH_DCL_INPUT_PS: case VKD3DSIH_DCL_OUTPUT:
                declaration = &instruction.declaration.dst;
                break;
            case VKD3DSIH_DCL_INPUT_SGV: case VKD3DSIH_DCL_INPUT_SIV:
            case VKD3DSIH_DCL_INPUT_PS_SIV:
            case VKD3DSIH_DCL_OUTPUT_SGV: case VKD3DSIH_DCL_OUTPUT_SIV:
                declaration = &instruction.declaration.register_semantic.reg;
                system_value = instruction.declaration.register_semantic.sysval_semantic;
                break;
            default:
                break;
        }

        if (instruction.handler_idx == VKD3DSIH_DCL_THREAD_GROUP &&
            !ql_shader_native_admit_compute_group(context, request->stage,
                instruction.declaration.thread_group_size.x,
                instruction.declaration.thread_group_size.y,
                instruction.declaration.thread_group_size.z)) {
            metadata->restricted = 1;
        }

        if (declaration != NULL) {
            observations |= register_observations(&declaration->reg);
            if(request->stage==QL_SHADER_STAGE_PIXEL && ql_shader_native_stage_io(context) &&
                (instruction.handler_idx==VKD3DSIH_DCL_INPUT_PS || instruction.handler_idx==VKD3DSIH_DCL_INPUT_PS_SIV)) {
                for(UINT i=0;i<request->input_count;++i)if(request->inputs[i].register_index==declaration->reg.idx[0].offset &&
                    request->inputs[i].component_type!=QL_SHADER_NATIVE_COMPONENT_FLOAT && instruction.flags!=VKD3DSIM_CONSTANT) observations|=1;
            }

            if (declaration->reg.type != VKD3DSPR_INPUT && declaration->reg.type != VKD3DSPR_OUTPUT &&
                !(request->stage == QL_SHADER_STAGE_PIXEL && declaration->reg.type == VKD3DSPR_COLOROUT)) {
                observations |= QL_SHADER_NATIVE_DECLARATION_REGISTER_KIND;
            }

            if (!ql_shader_native_admit_declaration(request, context, instruction.handler_idx,
                declaration->reg.idx[0].offset, declaration->write_mask, system_value, observations)) {
                metadata->restricted = 1;
            }
        }

        {
            uint32_t index, destination_mask = 0;

            for (index = 0; index < instruction.dst_count; ++index) {
                const struct vkd3d_shader_dst_param *dst = &instruction.dst[index];
                destination_mask |= dst->write_mask;

                if (dst->reg.type == VKD3DSPR_OUTPUT || dst->reg.type == VKD3DSPR_INPUT ||
                    (request->stage == QL_SHADER_STAGE_PIXEL && dst->reg.type == VKD3DSPR_COLOROUT)) {
                    uint32_t role = dst->reg.type == VKD3DSPR_INPUT ?
                        QL_SHADER_NATIVE_USE_INPUT_WRITE : QL_SHADER_NATIVE_USE_OUTPUT_WRITE;

                    if (!ql_shader_native_observe_use(context, role, dst->reg.idx[0].offset,
                        0, dst->write_mask, register_observations(&dst->reg))) {
                        metadata->restricted = 1;
                    }
                }
            }

            for (index = 0; index < instruction.src_count; ++index) {
                const uint32_t source_mask=native_source_mask(&instruction,destination_mask,ql_shader_native_pixel_dot_products(context),index,2);
                const struct vkd3d_shader_src_param *src = &instruction.src[index];

                if(src->reg.type==VKD3DSPR_CONSTBUFFER) {
                    const struct vkd3d_shader_register *reg=&src->reg;
                    const UINT vector_index=version.minor==1?2:1;
                    const struct vkd3d_shader_src_param *relative=reg->idx[vector_index].rel_addr;
                    uint32_t invalid=!resources || ((reg->lightning_extended_operand || src->modifiers) && !source_extensions) || reg->modifier!=VKD3DSPRM_NONE ||
                        reg->idx[0].rel_addr || reg->idx[version.minor==1?1:2].rel_addr;
                    uint32_t id=reg->idx[0].offset,buffer=version.minor==1?reg->idx[1].offset:id,vector=reg->idx[vector_index].offset;
                    if(version.minor==0)invalid|=reg->idx[2].offset!=UINT32_MAX;
                    if(relative){
                        if(!native_uniform_index_shape(reg,arithmetic_temps,arithmetic_initialized))invalid=1;
                        if(relative->reg.type==VKD3DSPR_INPUT && !ql_shader_native_observe_use(context,QL_SHADER_NATIVE_USE_INPUT_READ,relative->reg.idx[0].offset,relative->swizzle,1,register_observations(&relative->reg)))invalid=1;
                        if(!ql_shader_native_constant_read_indexed(context,id,buffer,src->swizzle,source_mask,invalid))metadata->restricted=1;
                    } else if(!ql_shader_native_constant_read(context,id,buffer,vector,src->swizzle,source_mask,invalid))metadata->restricted=1;
                }
                if (src->reg.type == VKD3DSPR_INPUT || src->reg.type == VKD3DSPR_OUTPUT ||
                    (request->stage == QL_SHADER_STAGE_PIXEL && src->reg.type == VKD3DSPR_COLOROUT)) {
                    uint32_t role = src->reg.type == VKD3DSPR_INPUT ?
                        QL_SHADER_NATIVE_USE_INPUT_READ : QL_SHADER_NATIVE_USE_OUTPUT_READ;

                    if (!ql_shader_native_observe_use(context, role, src->reg.idx[0].offset,
                        src->swizzle, source_mask, register_observations(&src->reg))) {
                        metadata->restricted = 1;
                    }
                }
            }
        }
    }

    if(flow_depth)metadata->restricted=1;
    shader_sm4_free(parser);
    return VKD3D_OK;
}

int32_t ql_shader_native_translate(const QL_SHADER_NATIVE_REQUEST *request,
    struct ql_shader_output *output)
{
    return ql_shader_native_translate_constants(request,NULL,output);
}
int32_t ql_shader_native_translate_constants(const QL_SHADER_NATIVE_REQUEST *request,
    const QL_SHADER_NATIVE_CONSTANT_PLAN *constants,struct ql_shader_output *output)
{
    return translate_native_resources(request,constants,NULL,FALSE,NULL,output,NULL,0);
}
int32_t ql_shader_native_translate_bindings(const QL_SHADER_NATIVE_REQUEST *request,const QL_SHADER_NATIVE_BINDING_PLAN *bindings,struct ql_shader_output *output)
{ return translate_native_resources(request,NULL,bindings,FALSE,NULL,output,NULL,0); }
static int32_t translate_native_resources(const QL_SHADER_NATIVE_REQUEST *request,const QL_SHADER_NATIVE_CONSTANT_PLAN *constants,const QL_SHADER_NATIVE_BINDING_PLAN *bindings,BOOL stage_io,const QL_SHADER_NATIVE_SO_PLAN *so,struct ql_shader_output *output,const QL_SHADER_NATIVE_LOGICAL_BINDING *mappings,UINT mapping_count)
{
    struct vkd3d_shader_resource_binding local_resources[192],*resources=local_resources;
    struct vkd3d_shader_push_constant_buffer local_buffers[64],*buffers=local_buffers;
    void *mapped_storage=NULL;
    struct vkd3d_shader_signature_element inputs[QL_SHADER_NATIVE_SIGNATURE_LIMIT];
    struct vkd3d_shader_signature_element outputs[QL_SHADER_NATIVE_SIGNATURE_LIMIT],patches[QL_SHADER_NATIVE_SIGNATURE_LIMIT];
    struct vkd3d_shader_desc desc;
    struct vkd3d_shader_code spirv = {0};
    struct vkd3d_shader_code_debug debug = {0};
    struct vkd3d_shader_interface_info interface_info = {0};
    struct vkd3d_shader_compile_arguments arguments = {0};
    const BOOL is_dxil = shader_is_dxil(request->tokens, (size_t)request->token_count * sizeof(*request->tokens));
    int status = VKD3D_OK;
    if (!is_dxil) {
        status = make_desc(request, inputs, outputs, patches, &desc, stage_io);
        if (status < 0) {
            return status;
        }
    }

    interface_info.stage = request->stage == QL_SHADER_STAGE_VERTEX ? VK_SHADER_STAGE_VERTEX_BIT :
        request->stage == QL_SHADER_STAGE_PIXEL ? VK_SHADER_STAGE_FRAGMENT_BIT : request->stage==QL_SHADER_STAGE_GEOMETRY?VK_SHADER_STAGE_GEOMETRY_BIT:request->stage==QL_SHADER_STAGE_HULL?VK_SHADER_STAGE_TESSELLATION_CONTROL_BIT:request->stage==QL_SHADER_STAGE_DOMAIN?VK_SHADER_STAGE_TESSELLATION_EVALUATION_BIT:VK_SHADER_STAGE_COMPUTE_BIT;
    interface_info.min_ssbo_alignment = QL_SHADER_SSBO_ALIGNMENT;
    if(constants) {
        if(constants->count>64)return VKD3D_ERROR_INVALID_ARGUMENT;
        for(uint32_t i=0;i<constants->count;++i) {
            const QL_SHADER_NATIVE_CONSTANT_BINDING *p=&constants->bindings[i];
            buffers[i].register_space=p->space;buffers[i].register_index=p->register_index;
            buffers[i].shader_visibility=(enum vkd3d_shader_visibility)p->visibility;
            buffers[i].offset=p->offset*4;buffers[i].size=p->words*4;
        }
        interface_info.push_constant_buffers=buffers;interface_info.push_constant_buffer_count=constants->count;
    }
    if(bindings) {
        if(bindings->count>64)return VKD3D_ERROR_INVALID_ARGUMENT;
        if(mapping_count){
            if(!mappings || mapping_count>QL_SHADER_MAX_INPUT/sizeof(*mappings))return VKD3D_ERROR_INVALID_ARGUMENT;
            for(UINT i=0;i<mapping_count;i++)if(mappings[i].binding>=bindings->count)return VKD3D_ERROR_INVALID_ARGUMENT;
            const SIZE_T bytes=(SIZE_T)mapping_count*(3*sizeof(*resources)+sizeof(*buffers));
            mapped_storage=vkd3d_calloc(1,bytes);if(!mapped_storage)return VKD3D_ERROR_OUT_OF_MEMORY;
            resources=mapped_storage;buffers=(struct vkd3d_shader_push_constant_buffer*)(resources+3*(SIZE_T)mapping_count);
        }else{memset(local_resources,0,sizeof(local_resources));memset(local_buffers,0,sizeof(local_buffers));}
        uint32_t cb_count=0,resource_count=0,raw_count=0;
        for(uint32_t i=0;i<(mapping_count?mapping_count:bindings->count);++i) {
            const QL_SHADER_NATIVE_LOGICAL_BINDING *map=mapping_count?&mappings[i]:NULL;
            const QL_SHADER_NATIVE_RESOURCE_BINDING *physical=&bindings->bindings[map?map->binding:i];
            QL_SHADER_NATIVE_RESOURCE_BINDING logical=*physical;
            if(map){logical.register_index=map->register_index;logical.space=map->space;
                if(logical.kind==QL_SHADER_NATIVE_BINDING_CONSTANTS){logical.words=map->words;logical.offset+=map->first;}
                else if(logical.kind==QL_SHADER_NATIVE_BINDING_IMAGE_ARRAY || logical.kind==QL_SHADER_NATIVE_BINDING_CBV_ARRAY || logical.kind==QL_SHADER_NATIVE_BINDING_SAMPLER_ARRAY || logical.kind==QL_SHADER_NATIVE_BINDING_UAV_ARRAY || logical.kind==QL_SHADER_NATIVE_BINDING_STORAGE_SRV_ARRAY || logical.kind==QL_SHADER_NATIVE_BINDING_TYPED_SRV_ARRAY || logical.kind==QL_SHADER_NATIVE_BINDING_MIXED_SRV_ARRAY || logical.kind==QL_SHADER_NATIVE_BINDING_STORAGE_IMAGE_ARRAY)logical.words=map->count;
            }
            const QL_SHADER_NATIVE_RESOURCE_BINDING *p=&logical;const UINT first_resource=resource_count;
            if(p->kind==QL_SHADER_NATIVE_BINDING_CONSTANTS) {
                struct vkd3d_shader_push_constant_buffer *cb=&buffers[cb_count++];
                cb->register_space=p->space;cb->register_index=p->register_index;cb->shader_visibility=(enum vkd3d_shader_visibility)p->visibility;cb->offset=p->offset*4;cb->size=p->words*4;
            } else if(p->kind==QL_SHADER_NATIVE_BINDING_MIXED_SRV_ARRAY){
                struct vkd3d_shader_resource_binding *image=&resources[resource_count++];
                image->type=VKD3D_SHADER_DESCRIPTOR_TYPE_SRV;image->register_space=p->space;image->register_index=p->register_index;image->register_count=p->words;image->shader_visibility=(enum vkd3d_shader_visibility)p->visibility;
                image->flags=VKD3D_SHADER_BINDING_FLAG_IMAGE|VKD3D_SHADER_BINDING_FLAG_BINDLESS|VKD3D_SHADER_BINDING_FLAG_LIGHTNING_FIXED_ARRAY;image->binding.set=0;image->binding.binding=p->offset;
                struct vkd3d_shader_resource_binding *buffer=&resources[resource_count++];*buffer=*image;
                buffer->flags=VKD3D_SHADER_BINDING_FLAG_BUFFER|VKD3D_SHADER_BINDING_FLAG_RAW_SSBO|VKD3D_SHADER_BINDING_FLAG_BINDLESS|VKD3D_SHADER_BINDING_FLAG_LIGHTNING_FIXED_ARRAY;buffer->binding.binding=p->offset+QL_SHADER_NATIVE_SRV_BUFFER_BINDING_BASE;
                struct vkd3d_shader_resource_binding *texel=&resources[resource_count++];*texel=*buffer;
                texel->flags&=~VKD3D_SHADER_BINDING_FLAG_RAW_SSBO;texel->binding.binding=p->offset+QL_SHADER_NATIVE_SRV_TEXEL_BINDING_BASE;raw_count++;
            } else if(p->kind==QL_SHADER_NATIVE_BINDING_STORAGE_SRV_ARRAY || p->kind==QL_SHADER_NATIVE_BINDING_UAV_ARRAY){
                struct vkd3d_shader_resource_binding *resource=&resources[resource_count++];resource->type=p->kind==QL_SHADER_NATIVE_BINDING_UAV_ARRAY?VKD3D_SHADER_DESCRIPTOR_TYPE_UAV:VKD3D_SHADER_DESCRIPTOR_TYPE_SRV;resource->register_space=p->space;resource->register_index=p->register_index;resource->register_count=p->words;resource->shader_visibility=(enum vkd3d_shader_visibility)p->visibility;resource->flags=VKD3D_SHADER_BINDING_FLAG_BUFFER|VKD3D_SHADER_BINDING_FLAG_RAW_SSBO|VKD3D_SHADER_BINDING_FLAG_BINDLESS|VKD3D_SHADER_BINDING_FLAG_LIGHTNING_FIXED_ARRAY;resource->binding.set=0;resource->binding.binding=p->offset;
                if(p->kind==QL_SHADER_NATIVE_BINDING_STORAGE_SRV_ARRAY){struct vkd3d_shader_resource_binding *texel=&resources[resource_count++];*texel=*resource;texel->flags&=~VKD3D_SHADER_BINDING_FLAG_RAW_SSBO;texel->binding.binding=p->offset+QL_SHADER_NATIVE_SRV_TEXEL_BINDING_BASE;}
                if(p->kind==QL_SHADER_NATIVE_BINDING_UAV_ARRAY){struct vkd3d_shader_resource_binding *texel=&resources[resource_count++];*texel=*resource;texel->flags&=~VKD3D_SHADER_BINDING_FLAG_RAW_SSBO;texel->binding.binding=p->offset+QL_SHADER_NATIVE_UAV_TEXEL_BINDING_BASE;}
                if(p->kind==QL_SHADER_NATIVE_BINDING_UAV_ARRAY){struct vkd3d_shader_resource_binding *counter=&resources[resource_count++];*counter=*resource;counter->flags=VKD3D_SHADER_BINDING_FLAG_AUX_BUFFER|VKD3D_SHADER_BINDING_FLAG_RAW_SSBO|VKD3D_SHADER_BINDING_FLAG_BINDLESS|VKD3D_SHADER_BINDING_FLAG_LIGHTNING_FIXED_ARRAY;counter->binding.binding=QL_SHADER_NATIVE_UAV_COUNTER_BINDING_BASE+p->offset;}
            } else if(p->kind==QL_SHADER_NATIVE_BINDING_CBV_ARRAY){
                struct vkd3d_shader_resource_binding *resource=&resources[resource_count++];resource->type=VKD3D_SHADER_DESCRIPTOR_TYPE_CBV;resource->register_space=p->space;resource->register_index=p->register_index;resource->register_count=p->words;resource->shader_visibility=(enum vkd3d_shader_visibility)p->visibility;resource->flags=VKD3D_SHADER_BINDING_FLAG_BUFFER|VKD3D_SHADER_BINDING_FLAG_BINDLESS|VKD3D_SHADER_BINDING_FLAG_LIGHTNING_FIXED_ARRAY;resource->binding.set=0;resource->binding.binding=p->offset;
            } else if(p->kind==QL_SHADER_NATIVE_BINDING_SAMPLED_IMAGE || p->kind==QL_SHADER_NATIVE_BINDING_SAMPLER || p->kind==QL_SHADER_NATIVE_BINDING_IMAGE_ARRAY || p->kind==QL_SHADER_NATIVE_BINDING_SAMPLER_ARRAY) {
                struct vkd3d_shader_resource_binding *resource=&resources[resource_count++];
                resource->type=(p->kind==QL_SHADER_NATIVE_BINDING_SAMPLED_IMAGE || p->kind==QL_SHADER_NATIVE_BINDING_IMAGE_ARRAY)?VKD3D_SHADER_DESCRIPTOR_TYPE_SRV:VKD3D_SHADER_DESCRIPTOR_TYPE_SAMPLER;
                resource->register_space=p->space;resource->register_index=p->register_index;
                resource->register_count=(p->kind==QL_SHADER_NATIVE_BINDING_IMAGE_ARRAY || p->kind==QL_SHADER_NATIVE_BINDING_SAMPLER_ARRAY)?p->words:1;resource->shader_visibility=(enum vkd3d_shader_visibility)p->visibility;
                resource->flags=VKD3D_SHADER_BINDING_FLAG_IMAGE;
                if(p->kind==QL_SHADER_NATIVE_BINDING_IMAGE_ARRAY || p->kind==QL_SHADER_NATIVE_BINDING_SAMPLER_ARRAY)resource->flags|=VKD3D_SHADER_BINDING_FLAG_BINDLESS|VKD3D_SHADER_BINDING_FLAG_LIGHTNING_FIXED_ARRAY;
                resource->binding.set=0;resource->binding.binding=p->offset;
                if(p->kind==QL_SHADER_NATIVE_BINDING_SAMPLED_IMAGE)raw_count++;
            } else if(p->kind==QL_SHADER_NATIVE_BINDING_STORAGE_IMAGE || p->kind==QL_SHADER_NATIVE_BINDING_STORAGE_IMAGE_ARRAY){
                struct vkd3d_shader_resource_binding *resource=&resources[resource_count++];resource->type=VKD3D_SHADER_DESCRIPTOR_TYPE_UAV;resource->register_space=p->space;resource->register_index=p->register_index;resource->register_count=p->kind==QL_SHADER_NATIVE_BINDING_STORAGE_IMAGE_ARRAY?p->words:1;resource->shader_visibility=(enum vkd3d_shader_visibility)p->visibility;resource->flags=VKD3D_SHADER_BINDING_FLAG_IMAGE;resource->binding.set=0;resource->binding.binding=p->offset;
                if(p->kind==QL_SHADER_NATIVE_BINDING_STORAGE_IMAGE_ARRAY)resource->flags|=VKD3D_SHADER_BINDING_FLAG_BINDLESS|VKD3D_SHADER_BINDING_FLAG_LIGHTNING_FIXED_ARRAY;
            } else if(p->kind==QL_SHADER_NATIVE_BINDING_TYPED_SRV || p->kind==QL_SHADER_NATIVE_BINDING_TYPED_UAV || p->kind==QL_SHADER_NATIVE_BINDING_TYPED_SRV_ARRAY) {
                struct vkd3d_shader_resource_binding *resource=&resources[resource_count++];resource->type=p->kind==QL_SHADER_NATIVE_BINDING_TYPED_UAV?VKD3D_SHADER_DESCRIPTOR_TYPE_UAV:VKD3D_SHADER_DESCRIPTOR_TYPE_SRV;
                resource->register_space=p->space;resource->register_index=p->register_index;resource->register_count=p->kind==QL_SHADER_NATIVE_BINDING_TYPED_SRV_ARRAY?p->words:1;resource->shader_visibility=(enum vkd3d_shader_visibility)p->visibility;
                resource->flags=VKD3D_SHADER_BINDING_FLAG_BUFFER;
                if(p->kind==QL_SHADER_NATIVE_BINDING_TYPED_SRV_ARRAY)resource->flags|=VKD3D_SHADER_BINDING_FLAG_BINDLESS|VKD3D_SHADER_BINDING_FLAG_LIGHTNING_FIXED_ARRAY;
                resource->binding.set=0;resource->binding.binding=p->offset+(p->kind==QL_SHADER_NATIVE_BINDING_TYPED_UAV?QL_SHADER_NATIVE_UAV_TEXEL_BINDING_BASE:QL_SHADER_NATIVE_SRV_TEXEL_BINDING_BASE);
                if(p->kind==QL_SHADER_NATIVE_BINDING_TYPED_SRV_ARRAY){struct vkd3d_shader_resource_binding *raw=&resources[resource_count++];*raw=*resource;raw->flags|=VKD3D_SHADER_BINDING_FLAG_RAW_SSBO;raw->binding.binding=p->offset;}raw_count++;
            } else if((p->kind==QL_SHADER_NATIVE_BINDING_DESCRIPTOR_SRV || p->kind==QL_SHADER_NATIVE_BINDING_DESCRIPTOR_UAV)) {
                struct vkd3d_shader_resource_binding *resource=&resources[resource_count++];
                resource->type=p->kind==QL_SHADER_NATIVE_BINDING_DESCRIPTOR_UAV?VKD3D_SHADER_DESCRIPTOR_TYPE_UAV:VKD3D_SHADER_DESCRIPTOR_TYPE_SRV;resource->register_space=p->space;resource->register_index=p->register_index;resource->register_count=1;resource->shader_visibility=(enum vkd3d_shader_visibility)p->visibility;
                resource->flags=VKD3D_SHADER_BINDING_FLAG_BUFFER|VKD3D_SHADER_BINDING_FLAG_RAW_SSBO;resource->binding.set=0;resource->binding.binding=p->offset;raw_count++;
                if(p->kind==QL_SHADER_NATIVE_BINDING_DESCRIPTOR_UAV){
                    struct vkd3d_shader_resource_binding *counter=&resources[resource_count++];*counter=*resource;
                    counter->flags=VKD3D_SHADER_BINDING_FLAG_AUX_BUFFER|VKD3D_SHADER_BINDING_FLAG_RAW_SSBO;
                    counter->binding.binding=QL_SHADER_NATIVE_UAV_COUNTER_BINDING_BASE+p->offset;
                }
            } else if(p->kind==QL_SHADER_NATIVE_BINDING_CBV || p->kind==QL_SHADER_NATIVE_BINDING_SRV || p->kind==QL_SHADER_NATIVE_BINDING_UAV || p->kind==QL_SHADER_NATIVE_BINDING_TABLE_CBV || p->kind==QL_SHADER_NATIVE_BINDING_ROOT_UNIFORM) {
                struct vkd3d_shader_resource_binding *resource=&resources[resource_count];resource->type=(p->kind==QL_SHADER_NATIVE_BINDING_CBV || p->kind==QL_SHADER_NATIVE_BINDING_TABLE_CBV || p->kind==QL_SHADER_NATIVE_BINDING_ROOT_UNIFORM)?VKD3D_SHADER_DESCRIPTOR_TYPE_CBV:p->kind==QL_SHADER_NATIVE_BINDING_SRV?VKD3D_SHADER_DESCRIPTOR_TYPE_SRV:VKD3D_SHADER_DESCRIPTOR_TYPE_UAV;
                resource->register_space=p->space;resource->register_index=p->register_index;resource->register_count=1;resource->shader_visibility=(enum vkd3d_shader_visibility)p->visibility;
                resource->flags=VKD3D_SHADER_BINDING_FLAG_BUFFER;resource->binding.set=0;if(p->kind==QL_SHADER_NATIVE_BINDING_TABLE_CBV || p->kind==QL_SHADER_NATIVE_BINDING_ROOT_UNIFORM){resource->binding.binding=p->offset;if(p->kind==QL_SHADER_NATIVE_BINDING_ROOT_UNIFORM)raw_count++;}else{resource->flags|=VKD3D_SHADER_BINDING_FLAG_RAW_VA;resource->binding.binding=raw_count++;}resource_count++;
            } else {vkd3d_free(mapped_storage);return VKD3D_ERROR_INVALID_ARGUMENT;}
            if(map)for(UINT n=first_resource;n<resource_count;n++)if(resources[n].flags&VKD3D_SHADER_BINDING_FLAG_BINDLESS){resources[n].descriptor_offset=map->first;resources[n].descriptor_table=physical->words;}
        }
        interface_info.push_constant_buffers=buffers;interface_info.push_constant_buffer_count=cb_count;
        interface_info.bindings=resources;interface_info.binding_count=resource_count;
    }
    struct vkd3d_shader_transform_feedback_element elements[32]={{0}};
    struct vkd3d_shader_transform_feedback_info xfb={0};
    BOOL component_lowering=FALSE;if(so)for(UINT i=0;i<so->count && i<32;++i){
        if(so->elements[i].stream || so->elements[i].mask!=15 || so->elements[i].register_index==UINT32_MAX)component_lowering=TRUE;
        for(UINT j=0;j<i;++j)if(so->elements[j].register_index==so->elements[i].register_index)component_lowering=TRUE;
    }
    if(so && !component_lowering){
        if(request->stage!=QL_SHADER_STAGE_GEOMETRY || so->count>32){vkd3d_free(mapped_storage);return VKD3D_ERROR_INVALID_ARGUMENT;}
        for(UINT i=0;i<so->count;++i){elements[i].stream_index=so->elements[i].stream;elements[i].semantic_name=NULL;
            elements[i].semantic_index=so->elements[i].register_index;elements[i].component_count=4;elements[i].output_slot=(uint8_t)so->elements[i].slot;}
        xfb.elements=elements;xfb.element_count=so->count;xfb.buffer_strides=so->strides;xfb.buffer_stride_count=4;interface_info.xfb_info=&xfb;
    }
    arguments.target = VKD3D_SHADER_TARGET_SPIRV_VULKAN_1_0;
    /* The module is shared by PSOs with different raster sample counts. Keep
     * sample_info/sample_pos dynamic until the actual pipeline is constructed. */
    const struct vkd3d_shader_parameter sample_count={
        .name=VKD3D_SHADER_PARAMETER_NAME_RASTERIZER_SAMPLE_COUNT,
        .type=VKD3D_SHADER_PARAMETER_TYPE_SPECIALIZATION_CONSTANT,
        .data_type=VKD3D_SHADER_PARAMETER_DATA_TYPE_UINT32,
        .specialization_constant={QL_SHADER_RASTERIZER_SAMPLE_COUNT_SPEC_ID},
    };
    arguments.parameter_count=1;
    arguments.parameters=&sample_count;
    const enum vkd3d_shader_target_extension storage_extension=VKD3D_SHADER_TARGET_EXTENSION_READ_STORAGE_IMAGE_WITHOUT_FORMAT;
    if(bindings)for(UINT i=0;i<bindings->count;++i)if(bindings->bindings[i].kind==QL_SHADER_NATIVE_BINDING_STORAGE_IMAGE || bindings->bindings[i].kind==QL_SHADER_NATIVE_BINDING_STORAGE_IMAGE_ARRAY || bindings->bindings[i].kind==QL_SHADER_NATIVE_BINDING_TYPED_UAV || bindings->bindings[i].kind==QL_SHADER_NATIVE_BINDING_UAV_ARRAY){arguments.target_extensions=&storage_extension;arguments.target_extension_count=1;break;}
    if (is_dxil) {
        struct vkd3d_shader_code dxil_input = {
            .code = request->tokens,
            .size = (size_t)request->token_count * sizeof(*request->tokens),
        };
        status = vkd3d_shader_compile_dxbc(&dxil_input, &spirv, &debug, 0, &interface_info, &arguments);
    } else {
        status = vkd3d_shader_compile_tokenized_desc(&desc, &spirv, &debug, 0, &interface_info, &arguments);
    }
    vkd3d_shader_free_shader_code_debug(&debug);
    vkd3d_free(mapped_storage);

    if (status < 0) {
        vkd3d_shader_free_shader_code(&spirv);
        return status;
    }

    output->code = spirv.code;
    output->bytes = spirv.size;
    output->flags = spirv.meta.flags;
    return status;
}

_Static_assert(VKD3D_SV_RENDER_TARGET_ARRAY_INDEX == QL_SHADER_NATIVE_SYSTEM_LAYER,"authoritative render-target array system value");

int32_t ql_shader_native_translate_stage_io(const QL_SHADER_NATIVE_REQUEST *request,const QL_SHADER_NATIVE_BINDING_PLAN *bindings,struct ql_shader_output *output)
{return translate_native_resources(request,NULL,bindings,TRUE,NULL,output,NULL,0);}

int32_t ql_shader_native_translate_mapped(const QL_SHADER_NATIVE_REQUEST *r,const QL_SHADER_NATIVE_BINDING_PLAN *b,const QL_SHADER_NATIVE_LOGICAL_BINDING *maps,UINT count,const QL_SHADER_NATIVE_SO_PLAN *so,struct ql_shader_output *out){return translate_native_resources(r,NULL,b,TRUE,so,out,maps,count);}

/* Compute arithmetic/control flow is validated by the upstream parser/compiler.
 * This boundary validates the driver-owned resource namespaces and footprints;
 * it does not duplicate the upstream instruction interpreter. */
extern int32_t ql_shader_native_general_graphics(const void*);
extern int32_t ql_shader_native_general_io(void*,uint32_t,uint32_t,uint32_t,uint32_t);
extern void ql_shader_native_hull_output_phase(void*);
extern int32_t ql_shader_native_general_resource(void*,uint32_t,uint32_t,uint32_t);
extern int32_t ql_shader_native_geometry_stream(const void*,uint32_t);
extern int32_t ql_shader_native_constant_range_declaration(void*,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t);
extern int32_t ql_shader_native_array_index(const void*,uint32_t,uint32_t);
extern int32_t ql_shader_native_sampled_range_declaration(void*,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t);
extern int32_t ql_shader_native_storage_image_declaration(void*,uint32_t,uint32_t,uint32_t,uint32_t);
extern int32_t ql_shader_native_typed_declaration(void*,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t);
extern int32_t ql_shader_native_compute_buffer_access(void*,uint32_t,uint32_t,uint32_t);
extern int32_t ql_shader_native_uav_access(void*,uint32_t,uint32_t);
extern int32_t ql_shader_native_storage_image_shape(void*,uint32_t,uint32_t);
/* Upstream's pinned SPIR-V backend asserts for an undeclared ordinary temp.
 * Check this structural invariant before invoking it, including address temps. */
extern int32_t ql_shader_native_tessellation_info(void*,uint32_t,uint32_t);
static BOOL native_register_operands(const struct vkd3d_shader_register *reg,UINT count,UINT depth,
    BOOL graphics,void *context,const UINT *input_range_base,const UINT *input_range_count)
{
    if(depth>3 || (reg->type==VKD3DSPR_TEMP && reg->idx[0].offset>=count))return FALSE;
    for(UINT i=0;i<3;++i){
        const struct vkd3d_shader_src_param *address=reg->idx[i].rel_addr;
        if(!address)continue;
        const struct vkd3d_shader_register *input=&address->reg;
        if(!native_register_operands(input,count,depth+1,graphics,context,input_range_base,input_range_count))return FALSE;
        if(graphics && (input->type==VKD3DSPR_INPUT || input->type==VKD3DSPR_INCONTROLPOINT)){
            const UINT dimension=input->idx[1].offset==UINT32_MAX?0:1;
            const UINT index=input->idx[dimension].offset;
            if(index>=32)return FALSE;
            const BOOL dynamic=input->idx[dimension].rel_addr!=NULL;
            const UINT first=dynamic?input_range_base[index]:index;
            const UINT registers=dynamic?input_range_count[index]:1;
            if(!registers)return FALSE;
            for(UINT n=0;n<registers;++n)if(!ql_shader_native_general_io(context,
                QL_SHADER_NATIVE_USE_INPUT_READ,first+n,address->swizzle,1))return FALSE;
        }
    }
    return TRUE;
}

struct native_map_state { uint32_t delta[4][128]; BOOL valid[4][128]; };
static UINT native_map_class(enum vkd3d_shader_register_type type){
    return type==VKD3DSPR_CONSTBUFFER?2:type==VKD3DSPR_RESOURCE?3:type==VKD3DSPR_UAV?4:type==VKD3DSPR_SAMPLER?5:0;
}
static BOOL native_map_instruction(struct vkd3d_shader_instruction *ins,
    const struct vkd3d_shader_version *version,const QL_SHADER_NATIVE_BINDING_PLAN *plan,
    const QL_SHADER_NATIVE_LOGICAL_BINDING *maps,UINT count,struct native_map_state *state)
{
    if(!count)return TRUE;
    if(version->major!=5 || version->minor!=1)return FALSE;
    struct vkd3d_shader_register *reg=NULL;UINT *first=NULL,*space=NULL;
    switch(ins->handler_idx){
    case VKD3DSIH_DCL_CONSTANT_BUFFER:reg=&ins->declaration.cb.src.reg;first=&ins->declaration.cb.register_index;space=&ins->declaration.cb.register_space;break;
    case VKD3DSIH_DCL:case VKD3DSIH_DCL_UAV_TYPED:reg=&ins->declaration.semantic.reg.reg;first=&ins->declaration.semantic.register_index;space=&ins->declaration.semantic.register_space;break;
    case VKD3DSIH_DCL_RESOURCE_RAW:case VKD3DSIH_DCL_UAV_RAW:reg=&ins->declaration.raw_resource.dst.reg;first=&ins->declaration.raw_resource.register_index;space=&ins->declaration.raw_resource.register_space;break;
    case VKD3DSIH_DCL_RESOURCE_STRUCTURED:case VKD3DSIH_DCL_UAV_STRUCTURED:reg=&ins->declaration.structured_resource.reg.reg;first=&ins->declaration.structured_resource.register_index;space=&ins->declaration.structured_resource.register_space;break;
    case VKD3DSIH_DCL_SAMPLER:reg=&ins->declaration.sampler.src.reg;first=&ins->declaration.sampler.register_index;space=&ins->declaration.sampler.register_space;break;
    default:break;
    }
    if(reg){
        const UINT cls=native_map_class(reg->type),id=reg->idx[0].offset,old=*first,last=reg->idx[2].offset;
        if(!cls || id>=128 || last<old || state->valid[cls-2][id])return FALSE;
        const QL_SHADER_NATIVE_LOGICAL_BINDING *map=NULL;
        for(UINT i=0;i<count;i++)if(maps[i].resource_class==cls && maps[i].space==*space && old>=maps[i].register_index &&
            (uint64_t)old<(uint64_t)maps[i].register_index+maps[i].count &&
            (last==UINT32_MAX || (uint64_t)last<(uint64_t)maps[i].register_index+maps[i].count)){map=&maps[i];break;}
        if(!map || map->binding>=plan->count)return FALSE;
        const QL_SHADER_NATIVE_RESOURCE_BINDING *physical=&plan->bindings[map->binding];
        const UINT bias=physical->kind==QL_SHADER_NATIVE_BINDING_CONSTANTS?0:map->first+old-map->register_index;
        const UINT mapped=physical->register_index+bias;
        const UINT length=last==UINT32_MAX?map->count-(old-map->register_index):last-old+1;
        if(!length || (uint64_t)mapped+length>UINT64_C(0x100000000))return FALSE;
        state->delta[cls-2][id]=mapped-old;state->valid[cls-2][id]=TRUE;
        *first=mapped;*space=physical->space;reg->idx[1].offset=mapped;reg->idx[2].offset=mapped+length-1;
        return TRUE;
    }
    for(UINT role=0;role<2;role++)for(UINT i=0;i<(role?ins->dst_count:ins->src_count);i++){
        struct vkd3d_shader_register *operand=role?(struct vkd3d_shader_register*)&ins->dst[i].reg:(struct vkd3d_shader_register*)&ins->src[i].reg;
        const UINT cls=native_map_class(operand->type);if(!cls)continue;const UINT id=operand->idx[0].offset;
        if(id>=128 || !state->valid[cls-2][id])return FALSE;
        operand->idx[1].offset+=state->delta[cls-2][id];
    }
    return TRUE;
}
static int32_t inspect_compute_mapped(const QL_SHADER_NATIVE_REQUEST *request,
    const QL_SHADER_NATIVE_BINDING_PLAN *bindings,struct ql_shader_metadata *metadata,void *context,
    const QL_SHADER_NATIVE_LOGICAL_BINDING *mappings,UINT mapping_count)
{
    struct vkd3d_shader_signature_element inputs[QL_SHADER_NATIVE_SIGNATURE_LIMIT],outputs[QL_SHADER_NATIVE_SIGNATURE_LIMIT],patches[QL_SHADER_NATIVE_SIGNATURE_LIMIT];
    struct vkd3d_shader_desc desc;struct vkd3d_shader_instruction ins;struct vkd3d_shader_version version;
    const DWORD *position;void *parser;uint64_t shared=0;UINT temporary_count=0;BOOL temps_declared=FALSE;struct native_map_state mapping_state={0};
    const BOOL tessellation=request->stage==QL_SHADER_STAGE_HULL || request->stage==QL_SHADER_STAGE_DOMAIN;
    BOOL hull_output_phase=FALSE;
    UINT input_range_base[32]={0},input_range_count[32]={0};
    UINT output_range_base[32]={0},output_range_count[32]={0};
    const BOOL graphics=ql_shader_native_general_graphics(context)!=0,sampled=ql_shader_native_sampled(context)!=0;
    if (shader_is_dxil(request->tokens, (size_t)request->token_count * sizeof(*request->tokens))) {
        uint32_t stage = QL_SHADER_STAGE_INVALID, major = 0, minor = 0;
        if (!ql_dx12_dxil_probe_bytes((const uint8_t *)request->tokens,
                (size_t)request->token_count * sizeof(*request->tokens), &stage, &major, &minor)) {
            return VKD3D_ERROR_INVALID_ARGUMENT;
        }
        metadata->stage = stage;
        metadata->major = major;
        metadata->minor = minor;
        metadata->restricted = stage != request->stage;
        return VKD3D_OK;
    }
    int status=make_desc(request,inputs,outputs,patches,&desc,graphics);if(status<0)return status;
    parser=shader_sm4_init(desc.byte_code,desc.byte_code_size,&desc.output_signature);if(!parser)return VKD3D_ERROR_INVALID_ARGUMENT;
    shader_sm4_read_header(parser,&position,&version);
    metadata->stage=request->stage;metadata->major=version.major;metadata->minor=version.minor;metadata->restricted=version.type!=(graphics?(request->stage==QL_SHADER_STAGE_VERTEX?VKD3D_SHADER_TYPE_VERTEX:request->stage==QL_SHADER_STAGE_GEOMETRY?VKD3D_SHADER_TYPE_GEOMETRY:request->stage==QL_SHADER_STAGE_HULL?VKD3D_SHADER_TYPE_HULL:request->stage==QL_SHADER_STAGE_DOMAIN?VKD3D_SHADER_TYPE_DOMAIN:VKD3D_SHADER_TYPE_PIXEL):VKD3D_SHADER_TYPE_COMPUTE);
    while(!shader_sm4_is_end(parser,&position)) {
        shader_sm4_read_instruction(parser,&position,&ins);
        if(!native_map_instruction(&ins,&version,bindings,mappings,mapping_count,&mapping_state)){metadata->restricted=1;break;}
        if(ins.handler_idx==VKD3DSIH_INVALID || ins.predicate || ins.coissue) { metadata->restricted=1;break; }
        BOOL declaration=FALSE;
        if(tessellation && ins.handler_idx==VKD3DSIH_HS_CONTROL_POINT_PHASE){hull_output_phase=TRUE;ql_shader_native_hull_output_phase(context);}
        if(tessellation && (ins.handler_idx==VKD3DSIH_HS_FORK_PHASE || ins.handler_idx==VKD3DSIH_HS_JOIN_PHASE))hull_output_phase=FALSE;
        if(tessellation && (ins.handler_idx==VKD3DSIH_HS_DECLS || ins.handler_idx==VKD3DSIH_HS_CONTROL_POINT_PHASE || ins.handler_idx==VKD3DSIH_HS_FORK_PHASE || ins.handler_idx==VKD3DSIH_HS_JOIN_PHASE)){temporary_count=0;temps_declared=FALSE;}
        switch(ins.handler_idx) {
        case VKD3DSIH_DCL_STREAM:case VKD3DSIH_EMIT_STREAM:case VKD3DSIH_CUT_STREAM:case VKD3DSIH_EMIT_THEN_CUT_STREAM:
            if(ins.src_count!=1 || ins.src[0].reg.type!=VKD3DSPR_STREAM || ins.src[0].reg.idx[0].rel_addr || !ql_shader_native_geometry_stream(context,ins.src[0].reg.idx[0].offset)){metadata->restricted=1;}
            declaration=TRUE;break;
        case VKD3DSIH_DCL_INPUT_CONTROL_POINT_COUNT:case VKD3DSIH_DCL_OUTPUT_CONTROL_POINT_COUNT:
            if(!tessellation || !ql_shader_native_tessellation_info(context,ins.handler_idx==VKD3DSIH_DCL_INPUT_CONTROL_POINT_COUNT?0:1,ins.declaration.count))metadata->restricted=1;
            declaration=TRUE;break;
        case VKD3DSIH_DCL_TESSELLATOR_DOMAIN:
            if(!tessellation || !ql_shader_native_tessellation_info(context,2,ins.declaration.tessellator_domain))metadata->restricted=1;
            declaration=TRUE;break;
        case VKD3DSIH_DCL_TESSELLATOR_PARTITIONING:
            if(!tessellation || !ql_shader_native_tessellation_info(context,3,ins.declaration.tessellator_partitioning))metadata->restricted=1;
            declaration=TRUE;break;
        case VKD3DSIH_DCL_TESSELLATOR_OUTPUT_PRIMITIVE:
            if(!tessellation || !ql_shader_native_tessellation_info(context,4,ins.declaration.tessellator_output_primitive))metadata->restricted=1;
            declaration=TRUE;break;
        case VKD3DSIH_DCL_INDEX_RANGE: {
            const struct vkd3d_shader_index_range *range=&ins.declaration.index_range;
            const struct vkd3d_shader_register *reg=&range->dst.reg;
            const BOOL output=request->stage==QL_SHADER_STAGE_VERTEX && reg->type==VKD3DSPR_OUTPUT;
            if(reg->type==VKD3DSPR_INPUT || reg->type==VKD3DSPR_INCONTROLPOINT || output){
                const UINT dimension=reg->idx[1].offset==UINT32_MAX?0:1;
                const UINT first=reg->idx[dimension].offset,count=range->register_count;
                if(first>=32 || !count || count>32-first)metadata->restricted=1;
                else for(UINT i=first;i<first+count;++i){if(output){output_range_base[i]=first;output_range_count[i]=count;}else{input_range_base[i]=first;input_range_count[i]=count;}}
            }
            declaration=TRUE;break;
        }
        case VKD3DSIH_DCL_TEMPS:
            if(temps_declared || ins.declaration.count>4096)metadata->restricted=1;
            temporary_count=ins.declaration.count;temps_declared=TRUE;declaration=TRUE;break;
        case VKD3DSIH_DCL_INPUT:case VKD3DSIH_DCL_INPUT_PS:case VKD3DSIH_DCL_OUTPUT:
        case VKD3DSIH_DCL_INPUT_SGV:case VKD3DSIH_DCL_INPUT_SIV:case VKD3DSIH_DCL_INPUT_PS_SGV:case VKD3DSIH_DCL_INPUT_PS_SIV:case VKD3DSIH_DCL_OUTPUT_SGV:case VKD3DSIH_DCL_OUTPUT_SIV:
            if(graphics){
                if(tessellation){declaration=TRUE;break;}
                /* Coverage is an implicit scalar operand, absent from the R0
                 * input signature. The publication pass supplies helper-zero
                 * semantics and admits only pixel-frequency coverage reads. */
                if(request->stage==QL_SHADER_STAGE_PIXEL && ins.handler_idx==VKD3DSIH_DCL_INPUT && ins.declaration.dst.reg.type==VKD3DSPR_COVERAGE){
                    const struct vkd3d_shader_dst_param *dst=&ins.declaration.dst;
                    if(dst->write_mask!=1 || dst->reg.idx[0].rel_addr || dst->reg.idx[1].rel_addr || dst->reg.idx[2].rel_addr)metadata->restricted=1;
                    declaration=TRUE;break;
                }
                if(request->stage==QL_SHADER_STAGE_PIXEL && ins.handler_idx==VKD3DSIH_DCL_OUTPUT){
                    const UINT type=ins.declaration.dst.reg.type;
                    const BOOL depth=type==VKD3DSPR_DEPTHOUT || type==VKD3DSPR_DEPTHOUTGE || type==VKD3DSPR_DEPTHOUTLE;
                    if(depth || type==VKD3DSPR_SAMPLEMASK){
                        const UINT component=depth?QL_SHADER_NATIVE_COMPONENT_FLOAT:QL_SHADER_NATIVE_COMPONENT_UINT;
                        BOOL found=FALSE;for(UINT i=0;i<request->output_count;++i){const QL_SHADER_NATIVE_SIGNATURE *p=&request->outputs[i];if(p->register_index==UINT32_MAX && p->system_value==0 && p->mask==1 && p->component_type==component)found=TRUE;}
                        if(!found || ins.declaration.dst.write_mask!=1)metadata->restricted=1;
                        declaration=TRUE;break;
                    }
                }
                if(request->stage==QL_SHADER_STAGE_GEOMETRY && ins.handler_idx==VKD3DSIH_DCL_INPUT && (ins.declaration.dst.reg.type==VKD3DSPR_PRIMID || ins.declaration.dst.reg.type==VKD3DSPR_GSINSTID)){declaration=TRUE;break;}
                const BOOL semantic=ins.handler_idx!=VKD3DSIH_DCL_INPUT && ins.handler_idx!=VKD3DSIH_DCL_INPUT_PS && ins.handler_idx!=VKD3DSIH_DCL_OUTPUT;
                const struct vkd3d_shader_dst_param *dst=semantic?&ins.declaration.register_semantic.reg:&ins.declaration.dst;
                const UINT sys=semantic?ins.declaration.register_semantic.sysval_semantic:VKD3D_SIV_NONE;
                UINT operation=ins.handler_idx;if(operation==VKD3DSIH_DCL_INPUT_PS_SGV)operation=VKD3DSIH_DCL_INPUT_PS_SIV;
                const BOOL geometry_input=request->stage==QL_SHADER_STAGE_GEOMETRY && dst->reg.type==VKD3DSPR_INPUT;
                const UINT reg=geometry_input?dst->reg.idx[1].offset:dst->reg.idx[0].offset;
                UINT invalid=register_observations(&dst->reg);
                if(geometry_input)invalid=dst->reg.idx[0].rel_addr || dst->reg.idx[1].rel_addr || dst->reg.idx[2].rel_addr || dst->reg.idx[2].offset!=UINT32_MAX || !dst->reg.idx[0].offset || dst->reg.idx[0].offset>32;
                if(!ql_shader_native_admit_declaration(request,context,operation,reg,dst->write_mask,sys,invalid))metadata->restricted=1;
                declaration=TRUE;
            }break;
        case VKD3DSIH_DCL_THREAD_GROUP:
            if(!ql_shader_native_admit_compute_group(context,request->stage,ins.declaration.thread_group_size.x,ins.declaration.thread_group_size.y,ins.declaration.thread_group_size.z))metadata->restricted=1;
            declaration=TRUE;break;
        case VKD3DSIH_DCL_CONSTANT_BUFFER: {
            const struct vkd3d_shader_constant_buffer *cb=&ins.declaration.cb;const struct vkd3d_shader_register *r=&cb->src.reg;
            UINT invalid=ins.flags&~VKD3DSI_INDEXED_DYNAMIC;
            invalid|=r->type!=VKD3DSPR_CONSTBUFFER || r->idx[0].rel_addr || r->idx[1].rel_addr || r->idx[2].rel_addr;
            invalid|=version.minor==1?(r->idx[1].offset!=cb->register_index || r->idx[2].offset<cb->register_index):(r->idx[1].offset!=cb->size || r->idx[2].offset!=UINT32_MAX);
            if(!ql_shader_native_constant_range_declaration(context,r->idx[0].offset,cb->register_index,cb->register_space,version.minor==1?r->idx[2].offset:cb->register_index,cb->size,invalid|((ins.flags&VKD3DSI_INDEXED_DYNAMIC)?2u:0u)))metadata->restricted=1;
            declaration=TRUE;break;
        }
        case VKD3DSIH_DCL_RESOURCE_RAW:case VKD3DSIH_DCL_UAV_RAW:
        case VKD3DSIH_DCL_RESOURCE_STRUCTURED:case VKD3DSIH_DCL_UAV_STRUCTURED: {
            const BOOL structured=ins.handler_idx==VKD3DSIH_DCL_RESOURCE_STRUCTURED || ins.handler_idx==VKD3DSIH_DCL_UAV_STRUCTURED;
            const BOOL uav=ins.handler_idx==VKD3DSIH_DCL_UAV_RAW || ins.handler_idx==VKD3DSIH_DCL_UAV_STRUCTURED;
            const struct vkd3d_shader_register *r=structured?&ins.declaration.structured_resource.reg.reg:&ins.declaration.raw_resource.dst.reg;
            UINT reg=structured?ins.declaration.structured_resource.register_index:ins.declaration.raw_resource.register_index;
            UINT space=structured?ins.declaration.structured_resource.register_space:ins.declaration.raw_resource.register_space;
            UINT invalid=r->type!=(uav?VKD3DSPR_UAV:VKD3DSPR_RESOURCE) || r->idx[0].rel_addr || r->idx[1].rel_addr || r->idx[2].rel_addr;
            invalid|=version.minor==1?(r->idx[1].offset!=reg || r->idx[2].offset<reg):(r->idx[1].offset!=UINT32_MAX || r->idx[2].offset!=UINT32_MAX);
            if(structured) {
                if(!ql_shader_native_structured_declaration(context,uav,r->idx[0].offset,reg,space,ins.declaration.structured_resource.byte_stride,invalid))metadata->restricted=1;
            } else if(!(uav?ql_shader_native_uav_declaration(context,r->idx[0].offset,reg,space,invalid):ql_shader_native_srv_declaration(context,r->idx[0].offset,reg,space,invalid)))metadata->restricted=1;
            if(!(uav?ql_shader_native_uav_range(context,r->idx[0].offset,version.minor==1?r->idx[2].offset:reg):ql_shader_native_srv_range(context,r->idx[0].offset,version.minor==1?r->idx[2].offset:reg)))metadata->restricted=1;
            declaration=TRUE;break;
        }
        case VKD3DSIH_DCL_TGSM_RAW:if(graphics)metadata->restricted=1;shared+=ins.declaration.tgsm_raw.byte_count;declaration=TRUE;break;
        case VKD3DSIH_DCL_TGSM_STRUCTURED:if(graphics)metadata->restricted=1;shared+=(uint64_t)ins.declaration.tgsm_structured.byte_stride*ins.declaration.tgsm_structured.structure_count;declaration=TRUE;break;
        case VKD3DSIH_DCL:case VKD3DSIH_DCL_UAV_TYPED:{
            const struct vkd3d_shader_semantic *sem=&ins.declaration.semantic;const struct vkd3d_shader_register *reg=&sem->reg.reg;const BOOL uav=ins.handler_idx==VKD3DSIH_DCL_UAV_TYPED;
            const UINT format=sem->resource_data_type==VKD3D_DATA_FLOAT?41:sem->resource_data_type==VKD3D_DATA_UINT?42:sem->resource_data_type==VKD3D_DATA_INT?43:0;
            UINT invalid=sem->resource_type!=VKD3D_SHADER_RESOURCE_BUFFER || reg->type!=(uav?VKD3DSPR_UAV:VKD3DSPR_RESOURCE) || reg->idx[0].rel_addr || reg->idx[1].rel_addr || reg->idx[2].rel_addr;
            invalid|=version.minor==1?(reg->idx[1].offset!=sem->register_index || reg->idx[2].offset<sem->register_index):(reg->idx[1].offset!=UINT32_MAX || reg->idx[2].offset!=UINT32_MAX);
            if(sampled && !uav && (sem->resource_type==VKD3D_SHADER_RESOURCE_TEXTURE_1D || sem->resource_type==VKD3D_SHADER_RESOURCE_TEXTURE_1DARRAY || sem->resource_type==VKD3D_SHADER_RESOURCE_TEXTURE_2D || sem->resource_type==VKD3D_SHADER_RESOURCE_TEXTURE_2DARRAY || sem->resource_type==VKD3D_SHADER_RESOURCE_TEXTURE_3D || sem->resource_type==VKD3D_SHADER_RESOURCE_TEXTURE_2DMS || sem->resource_type==VKD3D_SHADER_RESOURCE_TEXTURE_2DMSARRAY || sem->resource_type==VKD3D_SHADER_RESOURCE_TEXTURE_CUBE || sem->resource_type==VKD3D_SHADER_RESOURCE_TEXTURE_CUBEARRAY)){
                invalid=reg->type!=VKD3DSPR_RESOURCE || !format || reg->idx[0].rel_addr || reg->idx[1].rel_addr || reg->idx[2].rel_addr;
                invalid|=version.minor==1?(reg->idx[1].offset!=sem->register_index || reg->idx[2].offset<sem->register_index):(reg->idx[1].offset!=UINT32_MAX || reg->idx[2].offset!=UINT32_MAX);
                if(!ql_shader_native_sampled_range_declaration(context,0,reg->idx[0].offset,sem->register_index,sem->register_space,version.minor==1?reg->idx[2].offset:sem->register_index,invalid))metadata->restricted=1;
                else {
                    UINT shape=0;
                    switch(sem->resource_type){
                    case VKD3D_SHADER_RESOURCE_TEXTURE_1D:shape=1;break;case VKD3D_SHADER_RESOURCE_TEXTURE_1DARRAY:shape=0x11;break;
                    case VKD3D_SHADER_RESOURCE_TEXTURE_2D:shape=2;break;case VKD3D_SHADER_RESOURCE_TEXTURE_2DARRAY:shape=0x12;break;
                    case VKD3D_SHADER_RESOURCE_TEXTURE_3D:shape=3;break;case VKD3D_SHADER_RESOURCE_TEXTURE_CUBE:shape=4;break;
                    case VKD3D_SHADER_RESOURCE_TEXTURE_CUBEARRAY:shape=0x14;break;case VKD3D_SHADER_RESOURCE_TEXTURE_2DMS:shape=0x22;break;
                    case VKD3D_SHADER_RESOURCE_TEXTURE_2DMSARRAY:shape=0x32;break;default:break;
                    }
                    shape|=(format==41?3u:format==42?1u:2u)<<8;
                    if(!ql_shader_native_image_shape(context,reg->idx[0].offset,shape))metadata->restricted=1;
                }
            }else if(sampled && uav && (sem->resource_type==VKD3D_SHADER_RESOURCE_TEXTURE_1D || sem->resource_type==VKD3D_SHADER_RESOURCE_TEXTURE_1DARRAY || sem->resource_type==VKD3D_SHADER_RESOURCE_TEXTURE_2D || sem->resource_type==VKD3D_SHADER_RESOURCE_TEXTURE_2DARRAY || sem->resource_type==VKD3D_SHADER_RESOURCE_TEXTURE_3D)){
                invalid=reg->type!=VKD3DSPR_UAV || !format || reg->idx[0].rel_addr || reg->idx[1].rel_addr || reg->idx[2].rel_addr;
                invalid|=version.minor==1?(reg->idx[1].offset!=sem->register_index || reg->idx[2].offset<sem->register_index):(reg->idx[1].offset!=UINT32_MAX || reg->idx[2].offset!=UINT32_MAX);
                if(!ql_shader_native_storage_image_declaration(context,reg->idx[0].offset,sem->register_index,sem->register_space,invalid))metadata->restricted=1;
                else {
                    const UINT shape=(sem->resource_type==VKD3D_SHADER_RESOURCE_TEXTURE_1D?1u:sem->resource_type==VKD3D_SHADER_RESOURCE_TEXTURE_1DARRAY?0x11u:sem->resource_type==VKD3D_SHADER_RESOURCE_TEXTURE_2D?2u:sem->resource_type==VKD3D_SHADER_RESOURCE_TEXTURE_2DARRAY?0x12u:3u)|((format==41?3u:format==42?1u:2u)<<8);
                    if(!ql_shader_native_storage_image_shape(context,reg->idx[0].offset,shape) || !ql_shader_native_uav_range(context,reg->idx[0].offset,version.minor==1?reg->idx[2].offset:sem->register_index))metadata->restricted=1;
                }
            }else{
                if(!ql_shader_native_typed_declaration(context,uav,reg->idx[0].offset,sem->register_index,sem->register_space,format,invalid))metadata->restricted=1;
                if(!(uav?ql_shader_native_uav_range(context,reg->idx[0].offset,version.minor==1?reg->idx[2].offset:sem->register_index):ql_shader_native_srv_range(context,reg->idx[0].offset,version.minor==1?reg->idx[2].offset:sem->register_index)))metadata->restricted=1;
            }
            declaration=TRUE;break;
        }
        case VKD3DSIH_DCL_SAMPLER:{
            const struct vkd3d_shader_sampler *sampler=&ins.declaration.sampler;const struct vkd3d_shader_register *reg=&sampler->src.reg;
            UINT invalid=reg->type!=VKD3DSPR_SAMPLER || reg->idx[0].rel_addr || reg->idx[1].rel_addr || reg->idx[2].rel_addr || (ins.flags&~VKD3DSI_SAMPLER_COMPARISON_MODE);
            invalid|=version.minor==1?(reg->idx[1].offset!=sampler->register_index || reg->idx[2].offset<sampler->register_index):(reg->idx[1].offset!=UINT32_MAX || reg->idx[2].offset!=UINT32_MAX);
            if(!sampled || !ql_shader_native_sampled_range_declaration(context,1,reg->idx[0].offset,sampler->register_index,sampler->register_space,version.minor==1?reg->idx[2].offset:sampler->register_index,invalid))metadata->restricted=1;
            else if(!ql_shader_native_sampler_mode(context,reg->idx[0].offset,!!(ins.flags&VKD3DSI_SAMPLER_COMPARISON_MODE)))metadata->restricted=1;
            declaration=TRUE;break;
        }
        default:break;
        }
        if(shared>32768)metadata->restricted=1;
        if(declaration)continue;
        /* Offset gathers have an extra operand before the resource. */
        const UINT resource_operand = (ins.handler_idx == VKD3DSIH_GATHER4_PO ||
            ins.handler_idx == VKD3DSIH_GATHER4_PO_C) ? 2 : 1;
        UINT shape = 0;
        if (resource_operand < ins.src_count && ins.src[resource_operand].reg.type == VKD3DSPR_RESOURCE)
            shape = ql_shader_native_declared_image_shape(context, ins.src[resource_operand].reg.idx[0].offset);
        if(ins.handler_idx==VKD3DSIH_LOD){
            const UINT coordinates=ins.src_count==3?ql_shader_native_lod_coordinates(context,ins.src[1].reg.idx[0].offset):0;
            if(request->stage!=QL_SHADER_STAGE_PIXEL || !coordinates || ins.dst_count!=1 || ins.flags || vkd3d_shader_instruction_has_texel_offset(&ins))metadata->restricted=1;
        }
        if((ins.handler_idx==VKD3DSIH_IMM_ATOMIC_ALLOC || ins.handler_idx==VKD3DSIH_IMM_ATOMIC_CONSUME) && (ins.src_count!=1 || !ql_shader_native_counter_access(context,ins.src[0].reg.idx[0].offset)))metadata->restricted=1;
        UINT destination_mask=0;for(UINT d=0;d<ins.dst_count;++d)destination_mask|=ins.dst[d].write_mask;
        for(UINT operand=0;operand<ins.src_count+ins.dst_count;++operand) {
            const BOOL source=operand>=ins.dst_count;
            const struct vkd3d_shader_src_param *src=source?&ins.src[operand-ins.dst_count]:NULL;
            const struct vkd3d_shader_register *r=source?&src->reg:&ins.dst[operand].reg;
            const UINT mask = source ? native_source_mask(&ins,destination_mask ? destination_mask : 15,
                TRUE,operand-ins.dst_count,shape) : ins.dst[operand].write_mask;
            if(!native_register_operands(r,temporary_count,0,graphics,context,input_range_base,input_range_count))metadata->restricted=1;
            if(graphics && tessellation && ((source && (r->type==VKD3DSPR_INCONTROLPOINT || (request->stage==QL_SHADER_STAGE_HULL && r->type==VKD3DSPR_INPUT))) || (!source && r->type==VKD3DSPR_OUTPUT && (request->stage==QL_SHADER_STAGE_DOMAIN || hull_output_phase)))){
                const UINT reg=source?r->idx[1].offset:r->idx[0].offset;
                const UINT io_register=reg;
                const UINT io_dimension=r->idx[1].offset==UINT32_MAX?0:1;
                const BOOL io_dynamic=source && r->idx[io_dimension].rel_addr;
                const UINT io_count=io_dynamic && io_register<32?input_range_count[io_register]:1;
                const UINT io_first=io_dynamic && io_register<32?input_range_base[io_register]:io_register;
                if(!io_count || io_register>=32)metadata->restricted=1;
                else for(UINT io_index=0;io_index<io_count;++io_index){if(!ql_shader_native_general_io(context,source?QL_SHADER_NATIVE_USE_INPUT_READ:QL_SHADER_NATIVE_USE_OUTPUT_WRITE,io_first+io_index,source?src->swizzle:0,mask))metadata->restricted=1;}
            }else if(graphics && !tessellation && (r->type==VKD3DSPR_INPUT || r->type==VKD3DSPR_OUTPUT || r->type==VKD3DSPR_COLOROUT)){
                const UINT io_register=(request->stage==QL_SHADER_STAGE_GEOMETRY && r->type==VKD3DSPR_INPUT)?r->idx[1].offset:r->idx[0].offset;
                const UINT io_dimension=r->idx[1].offset==UINT32_MAX?0:1;
                const BOOL io_dynamic=r->idx[io_dimension].rel_addr && (source || (request->stage==QL_SHADER_STAGE_VERTEX && r->type==VKD3DSPR_OUTPUT));
                const UINT io_count=io_dynamic && io_register<32?(source?input_range_count[io_register]:output_range_count[io_register]):1;
                const UINT io_first=io_dynamic && io_register<32?(source?input_range_base[io_register]:output_range_base[io_register]):io_register;
                if(!io_count || io_register>=32)metadata->restricted=1;
                else for(UINT io_index=0;io_index<io_count;++io_index){if(!ql_shader_native_general_io(context,source?QL_SHADER_NATIVE_USE_INPUT_READ:QL_SHADER_NATIVE_USE_OUTPUT_WRITE,io_first+io_index,source?src->swizzle:0,mask))metadata->restricted=1;}
            } else if(r->type==VKD3DSPR_RESOURCE || r->type==VKD3DSPR_UAV || (sampled && r->type==VKD3DSPR_SAMPLER)) {
                const UINT id=r->idx[0].offset,reg=version.minor==1?r->idx[1].offset:id;
                if(r->type==VKD3DSPR_UAV){
                    const BOOL atomic=(ins.handler_idx>=VKD3DSIH_ATOMIC_AND && ins.handler_idx<=VKD3DSIH_ATOMIC_XOR)||(ins.handler_idx>=VKD3DSIH_IMM_ATOMIC_ALLOC && ins.handler_idx<=VKD3DSIH_IMM_ATOMIC_XOR);
                    const UINT access=ins.handler_idx==VKD3DSIH_BUFINFO || ins.handler_idx==VKD3DSIH_RESINFO?0:atomic?QL_SHADER_NATIVE_RESOURCE_ACCESS_READ|QL_SHADER_NATIVE_RESOURCE_ACCESS_WRITE|QL_SHADER_NATIVE_RESOURCE_ACCESS_ATOMIC:source?QL_SHADER_NATIVE_RESOURCE_ACCESS_READ:QL_SHADER_NATIVE_RESOURCE_ACCESS_WRITE;
                    if(!ql_shader_native_uav_access(context,id,access))metadata->restricted=1;
                }
                if(r->type==VKD3DSPR_RESOURCE && (ins.handler_idx==VKD3DSIH_SAMPLE_C || ins.handler_idx==VKD3DSIH_SAMPLE_C_LZ || ins.handler_idx==VKD3DSIH_SAMPLE_C_FEEDBACK || ins.handler_idx==VKD3DSIH_SAMPLE_C_LZ_FEEDBACK || ins.handler_idx==VKD3DSIH_GATHER4_C || ins.handler_idx==VKD3DSIH_GATHER4_PO_C || ins.handler_idx==VKD3DSIH_GATHER4_C_FEEDBACK || ins.handler_idx==VKD3DSIH_GATHER4_PO_C_FEEDBACK) && !ql_shader_native_image_comparison(context,id))metadata->restricted=1;
                if(r->idx[0].rel_addr || (r->idx[1].rel_addr && !ql_shader_native_array_index(context,r->type==VKD3DSPR_SAMPLER?2:r->type==VKD3DSPR_UAV?1:0,id)) || r->idx[2].rel_addr ||
                    !((graphics||sampled)?ql_shader_native_general_resource(context,r->type==VKD3DSPR_UAV?1:r->type==VKD3DSPR_SAMPLER?2:0,id,reg):ql_shader_native_compute_buffer_access(context,r->type==VKD3DSPR_UAV,id,reg)))metadata->restricted=1;
            } else if(r->type==VKD3DSPR_CONSTBUFFER) {
                const UINT vector_index=version.minor==1?2:1,id=r->idx[0].offset,reg=version.minor==1?r->idx[1].offset:id;
                UINT invalid=r->idx[0].rel_addr!=NULL || (r->idx[version.minor==1?1:2].rel_addr!=NULL && !ql_shader_native_array_index(context,3,id));
                if(!src || !(r->idx[vector_index].rel_addr?ql_shader_native_constant_read_indexed(context,id,reg,src->swizzle,mask,invalid):ql_shader_native_constant_read(context,id,reg,r->idx[vector_index].offset,src->swizzle,mask,invalid)))metadata->restricted=1;
            }
        }
    }
    shader_sm4_free(parser);return VKD3D_OK;
}

int32_t ql_shader_native_inspect_compute(const QL_SHADER_NATIVE_REQUEST *r,const QL_SHADER_NATIVE_BINDING_PLAN *b,struct ql_shader_metadata *m,void *c){return inspect_compute_mapped(r,b,m,c,NULL,0);}
int32_t ql_shader_native_inspect_mapped(const QL_SHADER_NATIVE_REQUEST *r,const QL_SHADER_NATIVE_BINDING_PLAN *b,const QL_SHADER_NATIVE_LOGICAL_BINDING *maps,UINT count,struct ql_shader_metadata *m,void *c){return inspect_compute_mapped(r,b,m,c,maps,count);}

int32_t ql_shader_native_translate_stream_output(const QL_SHADER_NATIVE_REQUEST *r,const QL_SHADER_NATIVE_BINDING_PLAN *b,const QL_SHADER_NATIVE_SO_PLAN *so,struct ql_shader_output *out)
{return translate_native_resources(r,NULL,b,TRUE,so,out,NULL,0);}

/* Temporary physical-interface lowering uses the same fallible heap boundary
 * as the no_std UMD. The compiler DLL owns its own independent heap calls. */
void *ql_dx12_stage_io_allocate(size_t bytes){return HeapAlloc(GetProcessHeap(),0,bytes);}
void ql_dx12_stage_io_free(void *pointer){if(pointer)HeapFree(GetProcessHeap(),0,pointer);}

/* Promote DXBC minimum-precision operands to full32-bit execution. The owned
 * token stream is compacted using genuine decoded operand counts; literals and
 * declaration data are never searched for operand-looking bit patterns.
 * Layout masks are from the pinned D3D12TokenizedProgramFormat.hpp. */
static BOOL promote_precision_operand(const DWORD **read,DWORD **write,const DWORD *end,UINT depth)
{
    if(*read>=end || depth>16)return FALSE;
    DWORD token=*(*read)++;DWORD *saved=(*write)++;*saved=token;
    if(token&0x80000000u){
        DWORD *last=NULL;DWORD extension;
        do{
            if(*read>=end)return FALSE;
            extension=*(*read)++;
            DWORD value=extension;
            if((value&63u)==1u){
                UINT precision=(value>>14)&7u;
                if(precision!=0 && precision!=1 && precision!=2 && precision!=4 && precision!=5)return FALSE;
                value&=~0x0001c000u;
                // A modifier extension with no remaining modifier has no effect.
                if((value&~0x80000000u)==1u)continue;
            }
            if(last)*last|=0x80000000u;
            last=(*write)++;*last=value&~0x80000000u;
        }while(extension&0x80000000u);
        if(!last)*saved&=~0x80000000u;
    }
    UINT dimensions=(token>>20)&3u;
    for(UINT i=0;i<dimensions;++i){
        UINT mode=(token>>(22+i*3))&7u;
        if(mode>4)return FALSE;
        UINT words=mode==0 || mode==3?1:mode==1 || mode==4?2:0;
        if((SIZE_T)(end-*read)<words)return FALSE;
        while(words--)*(*write)++=*(*read)++;
        if(mode>=2 && !promote_precision_operand(read,write,end,depth+1))return FALSE;
    }
    UINT type=(token>>12)&255u;
    if(type==4 || type==5){
        UINT components=token&3u;
        UINT words=components==1?1:components==2?4:0;
        if(!words)return FALSE;
        if(type==5)words*=2;
        if((SIZE_T)(end-*read)<words)return FALSE;
        while(words--)*(*write)++=*(*read)++;
    }
    return TRUE;
}
int32_t ql_shader_native_promote_precision(DWORD *tokens,UINT count,UINT *output_count)
{
    if(!tokens || !output_count || count<2)return VKD3D_ERROR_INVALID_ARGUMENT;
    if(count>=QL_SHADER_DXBC_HEADER_BYTES/sizeof(DWORD) && tokens[0]==QL_SHADER_DXBC_FOURCC){
        if(tokens[6]!=(DWORD)(count*sizeof(DWORD)))return VKD3D_ERROR_INVALID_ARGUMENT;
        *output_count=count;return VKD3D_OK;
    }
    if(tokens[1]!=count)return VKD3D_ERROR_INVALID_ARGUMENT;
    BOOL needed=FALSE;
    for(UINT at=2;at<count;){
        UINT opcode=tokens[at]&0x7ffu,length=(tokens[at]>>24)&127u;
        if(opcode==53u){if(count-at<2)return VKD3D_ERROR_INVALID_ARGUMENT;length=tokens[at+1];}
        if(!length || length>count-at)return VKD3D_ERROR_INVALID_ARGUMENT;
        if(opcode==106u && (tokens[at]&0x10000u))needed=TRUE;
        at+=length;
    }
    if(!needed){*output_count=count;return VKD3D_OK;}
    struct vkd3d_shader_signature signature={0};
    struct vkd3d_shader_instruction instruction;struct vkd3d_shader_version version;
    const DWORD *position;DWORD *write=tokens+2;
    void *parser=shader_sm4_init(tokens,(SIZE_T)count*sizeof(*tokens),&signature);
    if(!parser)return VKD3D_ERROR_INVALID_ARGUMENT;
    shader_sm4_read_header(parser,&position,&version);
    int32_t status=VKD3D_OK;
    while(!shader_sm4_is_end(parser,&position)){
        const DWORD *begin=position;
        shader_sm4_read_instruction(parser,&position,&instruction);
        if(instruction.handler_idx==VKD3DSIH_INVALID || position<=begin){status=VKD3D_ERROR_INVALID_ARGUMENT;break;}
        const DWORD *read=begin;DWORD *start=write;DWORD opcode=*read++;
        *write++=opcode;
        if(opcode&0x80000000u){DWORD extension;do{if(read>=position){status=VKD3D_ERROR_INVALID_ARGUMENT;break;}extension=*read++;*write++=extension;}while(extension&0x80000000u);if(status<0)break;}
        UINT operands=instruction.dst_count+instruction.src_count;
        switch(instruction.handler_idx){
        case VKD3DSIH_DCL_INPUT:case VKD3DSIH_DCL_INPUT_PS:case VKD3DSIH_DCL_OUTPUT:
        case VKD3DSIH_DCL_INPUT_SGV:case VKD3DSIH_DCL_INPUT_SIV:case VKD3DSIH_DCL_INPUT_PS_SGV:
        case VKD3DSIH_DCL_INPUT_PS_SIV:case VKD3DSIH_DCL_OUTPUT_SGV:case VKD3DSIH_DCL_OUTPUT_SIV:operands=1;break;
        default:break;
        }
        for(UINT i=0;i<operands;++i)if(!promote_precision_operand(&read,&write,position,0)){status=VKD3D_ERROR_INVALID_ARGUMENT;break;}
        if(status<0)break;
        while(read<position)*write++=*read++;
        if(instruction.handler_idx==VKD3DSIH_DCL_GLOBAL_FLAGS)*start&=~0x10000u;
        if((opcode&0x7ffu)!=53u){
            SIZE_T length=write-start;if(!length || length>127){status=VKD3D_ERROR_INVALID_ARGUMENT;break;}
            *start=(*start&~0x7f000000u)|((DWORD)length<<24);
        }
    }
    shader_sm4_free(parser);
    if(status==VKD3D_OK){tokens[1]=(UINT)(write-tokens);*output_count=tokens[1];}
    return status;
}
