/*
 * Module: lightning.direct3d12_umd.native_shaders_abi
 * Purpose: Normalize genuine R0 root/shader arguments into owned native objects.
 * Created: 2026-10-24
 * Architecture: Official WDK layouts stay here; Rust owns typed lifetimes and the
 * exact sibling compiler snapshots raw tokens before real module construction.
 */
#include "native_shaders.h"
#include "native_descriptors.h"
#include "native_pixel_shaders.h"
#include "shader_native_loader.h"
#include "backend_native_shader.h"
#include <string.h>
#include <limits.h>

/* Both x64 ABIs use RAX for size and leave RSP unchanged. Reuse the page
 * probe supplied by the linked Rust compiler-builtins for these larger plans. */
#pragma comment(linker, "/alternatename:__chkstk=___chkstk_ms")

#define QLDX12_MORE_DATA ((HRESULT)0x887a0003)

HRESULT ql_dx12_native_shader_module_create(uintptr_t adapter, const uint32_t *words,
    SIZE_T bytes, uintptr_t *owner);

_Static_assert(QLDX12_SUPPORTED_ROOT_FLAGS == (D3D12DDI_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT |
    D3D12DDI_ROOT_SIGNATURE_FLAG_DENY_VERTEX_SHADER_ROOT_ACCESS | D3D12DDI_ROOT_SIGNATURE_FLAG_DENY_HULL_SHADER_ROOT_ACCESS |
    D3D12DDI_ROOT_SIGNATURE_FLAG_DENY_DOMAIN_SHADER_ROOT_ACCESS | D3D12DDI_ROOT_SIGNATURE_FLAG_DENY_GEOMETRY_SHADER_ROOT_ACCESS |
    D3D12DDI_ROOT_SIGNATURE_FLAG_DENY_PIXEL_SHADER_ROOT_ACCESS | D3D12DDI_ROOT_SIGNATURE_FLAG_ALLOW_STREAM_OUTPUT), "R0 graphics root access flags");

unsigned char ql_dx12_root_plan_valid(const QLDX12_ROOT_PLAN *plan);

/* Keep the application root indices stable. Additional table elements get
 * independent Vulkan bindings after the last application root parameter. */
static BOOL add_descriptor_ranges(QLDX12_ROOT_PLAN *plan, UINT root_index, const D3D12DDI_ROOT_PARAMETER *parameter,BOOL compact)
{
    const D3D12DDI_ROOT_DESCRIPTOR_TABLE *table = &parameter->DescriptorTable;
    if (!table->pDescriptorRanges || !table->NumDescriptorRanges)
        return FALSE;
    UINT next_offset = 0;
    for (UINT r = 0; r < table->NumDescriptorRanges; ++r) {
        D3D12DDI_DESCRIPTOR_RANGE snapshot=table->pDescriptorRanges[r];
        const D3D12DDI_DESCRIPTOR_RANGE *range=&snapshot;
        const BOOL additional=r!=0;
        const UINT offset = range->OffsetInDescriptorsFromTableStart == UINT_MAX ? next_offset : range->OffsetInDescriptorsFromTableStart;
        UINT kind;
        switch (range->RangeType) {
        case D3D12DDI_DESCRIPTOR_RANGE_TYPE_CBV: kind = 5; break;
        case D3D12DDI_DESCRIPTOR_RANGE_TYPE_SRV: kind = 6; break;
        case D3D12DDI_DESCRIPTOR_RANGE_TYPE_UAV: kind = 7; break;
        case D3D12DDI_DESCRIPTOR_RANGE_TYPE_SAMPLER: kind = 8; break;
        default: return FALSE;
        }
        if (additional && ((plan->parameters[root_index].kind == 8 || plan->parameters[root_index].kind == 10) != (kind == 8)))
            return FALSE;
        if (!range->NumDescriptors ||
            range->NumDescriptors > UINT_MAX - offset ||
            range->BaseShaderRegister > UINT_MAX - (range->NumDescriptors - 1))
            return FALSE;
        /* Large caller tables can still have a small physical layout. Join
         * only contiguous SRV register/heap runs in one space. Existing small
         * tables keep their established per-range bindings and image shapes. */
        if(kind==6 && table->NumDescriptorRanges>QLDX12_ROOT_PARAMETER_LIMIT){
            while(r<table->NumDescriptorRanges-1 && snapshot.NumDescriptors<128){
                const D3D12DDI_DESCRIPTOR_RANGE next=table->pDescriptorRanges[r+1];
                const UINT next_heap=next.OffsetInDescriptorsFromTableStart==UINT_MAX?offset+snapshot.NumDescriptors:next.OffsetInDescriptorsFromTableStart;
                if(next.RangeType!=D3D12DDI_DESCRIPTOR_RANGE_TYPE_SRV || next.RegisterSpace!=snapshot.RegisterSpace ||
                    !next.NumDescriptors || next.NumDescriptors>128-snapshot.NumDescriptors ||
                    (UINT64)next.BaseShaderRegister!=(UINT64)snapshot.BaseShaderRegister+snapshot.NumDescriptors ||
                    next_heap!=offset+snapshot.NumDescriptors || next.NumDescriptors>UINT_MAX-next_heap)break;
                snapshot.NumDescriptors+=next.NumDescriptors;++r;
            }
        }
        if(kind==5 && range->NumDescriptors>1 && range->NumDescriptors<=14){UINT binding=root_index;if(additional){if(plan->count==QLDX12_ROOT_PARAMETER_LIMIT)return FALSE;binding=plan->count++;}plan->table_parameter[binding]=(uint8_t)root_index;plan->range_counts[binding]=(UINT16)range->NumDescriptors;plan->parameters[binding]=(QLDX12_ROOT_PARAMETER){12,range->BaseShaderRegister,range->RegisterSpace,offset,parameter->ShaderVisibility,binding};next_offset=offset+range->NumDescriptors;continue;}
        if((kind==6 && range->NumDescriptors>(compact?1u:32u)) || (kind==8 && range->NumDescriptors>(compact?1u:8u))){
            if(range->NumDescriptors>(kind==6?128u:16u))return FALSE;
            UINT binding=root_index;if(additional){if(plan->count==QLDX12_ROOT_PARAMETER_LIMIT)return FALSE;binding=plan->count++;}
            plan->table_parameter[binding]=(uint8_t)root_index;plan->range_counts[binding]=(UINT16)range->NumDescriptors;
            plan->parameters[binding]=(QLDX12_ROOT_PARAMETER){kind==6?9u:10u,range->BaseShaderRegister,range->RegisterSpace,offset,parameter->ShaderVisibility,binding};
            next_offset=offset+range->NumDescriptors;continue;
        }
        for (UINT n = 0; n < range->NumDescriptors; ++n) {
            UINT binding = root_index;
            if (additional || n) {
                if (plan->count == QLDX12_ROOT_PARAMETER_LIMIT) return FALSE;
                binding = plan->count++;
            }
            plan->table_parameter[binding] = (uint8_t)root_index;
            plan->parameters[binding] = (QLDX12_ROOT_PARAMETER){
                kind, range->BaseShaderRegister + n, range->RegisterSpace, offset + n,
                parameter->ShaderVisibility, binding
            };
        }
        next_offset = offset + range->NumDescriptors;
    }
    return TRUE;
}

static UINT static_sampler_bits(FLOAT v){UINT bits;memcpy(&bits,&v,sizeof(bits));return bits;}
extern HRESULT ql_dx12_native_sampler_normalize(const QLDX12_ND_SAMPLER*,QLDX12_ND_SAMPLER_PLAN*);
_Static_assert(sizeof(QLDX12_ND_SAMPLER_PLAN)==13*sizeof(UINT),"root static sampler plan");
static BOOL add_static_samplers(const D3D12DDI_ROOT_SIGNATURE *root,QLDX12_ROOT_PLAN *plan){
 for(UINT i=0;i<root->NumStaticSamplers;++i){
  const D3D12DDI_STATIC_SAMPLER desc=root->pStaticSamplers[i];if(plan->count>=64 || desc.ShaderVisibility>D3D12DDI_SHADER_VISIBILITY_PIXEL || (UINT)desc.BorderColor>D3D12DDI_STATIC_BORDER_COLOR_OPAQUE_WHITE)return FALSE;
  QLDX12_ND_SAMPLER shape={desc.Filter,desc.AddressU,desc.AddressV,desc.AddressW,static_sampler_bits(desc.MipLODBias),desc.MaxAnisotropy,desc.ComparisonFunc,0,0,0,0,static_sampler_bits(desc.MinLOD),static_sampler_bits(desc.MaxLOD)};
  if(desc.BorderColor==D3D12DDI_STATIC_BORDER_COLOR_OPAQUE_BLACK)shape.border_a=static_sampler_bits(1);
  if(desc.BorderColor==D3D12DDI_STATIC_BORDER_COLOR_OPAQUE_WHITE)shape.border_r=shape.border_g=shape.border_b=shape.border_a=static_sampler_bits(1);
  QLDX12_ND_SAMPLER_PLAN sampler={0};if(FAILED(ql_dx12_native_sampler_normalize(&shape,&sampler)))return FALSE;UINT index=plan->count++;plan->parameters[index]=(QLDX12_ROOT_PARAMETER){11,desc.ShaderRegister,desc.RegisterSpace,0,desc.ShaderVisibility,index};memcpy(plan->static_samplers[index],&sampler,sizeof(sampler));
 }
 return TRUE;
}
static BOOL normalized_root_mode(const D3D12DDIARG_CREATE_ROOT_SIGNATURE_0001 *args,
    D3D12DDI_ROOT_SIGNATURE *root,QLDX12_ROOT_PLAN *plan,BOOL compact)
{
    if(!args || !args->pRootSignature || args->NodeMask>1)return FALSE;
    *root=*args->pRootSignature;ZeroMemory(plan,sizeof(*plan));
    if(root->NumParameters>64 || ((root->NumParameters!=0)!=(root->pRootParameters!=NULL)) || root->NumStaticSamplers>64 || ((root->NumStaticSamplers!=0)!=(root->pStaticSamplers!=NULL)) ||
        (root->Flags&~QLDX12_SUPPORTED_ROOT_FLAGS))return FALSE;
    plan->root_count = plan->count = root->NumParameters;
    UINT cost=0;
    for(UINT i=0;i<root->NumParameters;++i) {
        const D3D12DDI_ROOT_PARAMETER original=root->pRootParameters[i];
        if(original.ShaderVisibility!=D3D12DDI_SHADER_VISIBILITY_ALL && original.ShaderVisibility!=D3D12DDI_SHADER_VISIBILITY_VERTEX && original.ShaderVisibility!=D3D12DDI_SHADER_VISIBILITY_PIXEL && original.ShaderVisibility!=D3D12DDI_SHADER_VISIBILITY_GEOMETRY && original.ShaderVisibility!=D3D12DDI_SHADER_VISIBILITY_HULL && original.ShaderVisibility!=D3D12DDI_SHADER_VISIBILITY_DOMAIN)return FALSE;
        QLDX12_ROOT_PARAMETER value={0};value.kind=original.ParameterType;value.visibility=original.ShaderVisibility;
        if(original.ParameterType==D3D12DDI_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS) {
            if(!original.Constants.Num32BitValues || original.Constants.Num32BitValues>64-cost)return FALSE;
            value.register_index=original.Constants.ShaderRegister;value.space=original.Constants.RegisterSpace;value.words=original.Constants.Num32BitValues;cost+=value.words;
        } else if(original.ParameterType==D3D12DDI_ROOT_PARAMETER_TYPE_CBV || original.ParameterType==D3D12DDI_ROOT_PARAMETER_TYPE_SRV || original.ParameterType==D3D12DDI_ROOT_PARAMETER_TYPE_UAV) {
            if(cost>62)return FALSE;cost+=2;value.register_index=original.Descriptor.ShaderRegister;value.space=original.Descriptor.RegisterSpace;

        } else if(original.ParameterType==D3D12DDI_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE){
            if (cost >= 64 || !add_descriptor_ranges(plan, i, &original,compact)) return FALSE;
            ++cost;

            continue;
        } else return FALSE;
        plan->parameters[i]=value;
    }
    // The actual compiler packs raw Vulkan addresses first (uvec2, alignment8)
    // and scalar root constants afterwards. Root cost remains exactly D3D64.
    for (UINT i = 0; i < plan->count; ++i) {
        QLDX12_ROOT_PARAMETER *p = &plan->parameters[i];
        if ((p->kind >= 2 && p->kind <= 4) || p->kind == 6 || p->kind == 7)
            p->offset = 2 * plan->descriptors++;
    }
    UINT words=2*plan->descriptors;
    for(UINT i=0;i<root->NumParameters;++i)if(plan->parameters[i].kind==D3D12DDI_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS){plan->parameters[i].offset=words;words+=plan->parameters[i].words;}

    plan->words = words;
    return add_static_samplers(root,plan) && ql_dx12_root_plan_valid(plan);
}

/* Normalization is CPU-only and publishes no owner. Keep established compact
 * roots unchanged; if expansion cannot fit,retain finite SRV/sampler ranges as
 * descriptor arrays. The original root/table/register/heap coordinates survive.
 * Layouts still requiring more than64 logical slots remain unsupported. */
static BOOL normalized_root(const D3D12DDIARG_CREATE_ROOT_SIGNATURE_0001 *args,
    D3D12DDI_ROOT_SIGNATURE *root,QLDX12_ROOT_PLAN *plan)
{
    return normalized_root_mode(args,root,plan,FALSE) || normalized_root_mode(args,root,plan,TRUE);
}

unsigned char ql_dx12_native_wide_root_valid(UINT,UINT,const QLDX12_WIDE_ROOT_ENTRY*);
HRESULT ql_dx12_native_root_create_wide(uintptr_t,UINT64,uintptr_t,UINT,UINT,UINT,const QLDX12_WIDE_ROOT_ENTRY*,UINT64*);

/* Snapshot the complete logical definition independently of the fixed shader
 * binding frame. Rust validates intervals,cost and ownership before publishing. */
static HRESULT snapshot_wide_root(const D3D12DDIARG_CREATE_ROOT_SIGNATURE_0001 *args,
    D3D12DDI_ROOT_SIGNATURE *root,QLDX12_WIDE_ROOT_ENTRY **output,UINT *entry_count)
{
    if(!args || !args->pRootSignature || args->NodeMask>1)return E_INVALIDARG;
    *root=*args->pRootSignature;
    if(root->NumParameters>64 || ((root->NumParameters!=0)!=(root->pRootParameters!=NULL)) ||
       ((root->NumStaticSamplers!=0)!=(root->pStaticSamplers!=NULL)) || (root->Flags&~QLDX12_SUPPORTED_ROOT_FLAGS))return E_INVALIDARG;
    UINT64 count=root->NumStaticSamplers;
    for(UINT i=0;i<root->NumParameters;++i){
        const D3D12DDI_ROOT_PARAMETER p=root->pRootParameters[i];
        if(p.ParameterType==D3D12DDI_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE){
            if(!p.DescriptorTable.NumDescriptorRanges || !p.DescriptorTable.pDescriptorRanges)return E_INVALIDARG;
            count+=p.DescriptorTable.NumDescriptorRanges;
        }else count++;
    }
    if(!count || count>UINT_MAX || count>SIZE_MAX/sizeof(QLDX12_WIDE_ROOT_ENTRY))return E_OUTOFMEMORY;
    QLDX12_WIDE_ROOT_ENTRY *entries=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,(SIZE_T)count*sizeof(*entries));
    if(!entries)return E_OUTOFMEMORY;
    HRESULT status=E_INVALIDARG;UINT used=0;
    for(UINT i=0;i<root->NumParameters;++i){
        const D3D12DDI_ROOT_PARAMETER p=root->pRootParameters[i];
        if(p.ParameterType==D3D12DDI_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE){
            UINT64 next=0;
            for(UINT j=0;j<p.DescriptorTable.NumDescriptorRanges;++j){
                if(used>=count)goto failed;
                const D3D12DDI_DESCRIPTOR_RANGE range=p.DescriptorTable.pDescriptorRanges[j];
                QLDX12_WIDE_ROOT_ENTRY *e=&entries[used++];
                e->root=i;e->register_index=range.BaseShaderRegister;e->space=range.RegisterSpace;e->count=range.NumDescriptors;e->visibility=p.ShaderVisibility;
                switch(range.RangeType){case D3D12DDI_DESCRIPTOR_RANGE_TYPE_CBV:e->kind=5;break;case D3D12DDI_DESCRIPTOR_RANGE_TYPE_SRV:e->kind=6;break;case D3D12DDI_DESCRIPTOR_RANGE_TYPE_UAV:e->kind=7;break;case D3D12DDI_DESCRIPTOR_RANGE_TYPE_SAMPLER:e->kind=8;break;default:goto failed;}
                const UINT64 offset=range.OffsetInDescriptorsFromTableStart==UINT_MAX?next:range.OffsetInDescriptorsFromTableStart;
                if(offset>UINT_MAX)goto failed;e->offset=(UINT)offset;
                next=range.NumDescriptors==UINT_MAX?UINT64_C(0x100000000):offset+range.NumDescriptors;
            }
        }else{
            if(used>=count)goto failed;QLDX12_WIDE_ROOT_ENTRY *e=&entries[used++];e->root=i;e->kind=p.ParameterType;e->visibility=p.ShaderVisibility;e->count=1;
            if(p.ParameterType==D3D12DDI_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS){e->register_index=p.Constants.ShaderRegister;e->space=p.Constants.RegisterSpace;e->count=p.Constants.Num32BitValues;}
            else if(p.ParameterType==D3D12DDI_ROOT_PARAMETER_TYPE_CBV || p.ParameterType==D3D12DDI_ROOT_PARAMETER_TYPE_SRV || p.ParameterType==D3D12DDI_ROOT_PARAMETER_TYPE_UAV){e->register_index=p.Descriptor.ShaderRegister;e->space=p.Descriptor.RegisterSpace;}
            else goto failed;
        }
    }
    for(UINT i=0;i<root->NumStaticSamplers;++i){
        if(used>=count)goto failed;
        const D3D12DDI_STATIC_SAMPLER desc=root->pStaticSamplers[i];
        if(desc.ShaderVisibility>D3D12DDI_SHADER_VISIBILITY_PIXEL || (UINT)desc.BorderColor>D3D12DDI_STATIC_BORDER_COLOR_OPAQUE_WHITE)goto failed;
        QLDX12_ND_SAMPLER shape={desc.Filter,desc.AddressU,desc.AddressV,desc.AddressW,static_sampler_bits(desc.MipLODBias),desc.MaxAnisotropy,desc.ComparisonFunc,0,0,0,0,static_sampler_bits(desc.MinLOD),static_sampler_bits(desc.MaxLOD)};
        if(desc.BorderColor==D3D12DDI_STATIC_BORDER_COLOR_OPAQUE_BLACK)shape.border_a=static_sampler_bits(1);
        if(desc.BorderColor==D3D12DDI_STATIC_BORDER_COLOR_OPAQUE_WHITE)shape.border_r=shape.border_g=shape.border_b=shape.border_a=static_sampler_bits(1);
        QLDX12_ND_SAMPLER_PLAN sampler={0};if(FAILED(ql_dx12_native_sampler_normalize(&shape,&sampler)))goto failed;
        QLDX12_WIDE_ROOT_ENTRY *e=&entries[used++];e->root=UINT_MAX;e->kind=11;e->register_index=desc.ShaderRegister;e->space=desc.RegisterSpace;e->count=1;e->visibility=desc.ShaderVisibility;memcpy(e->sampler,&sampler,sizeof(sampler));
    }
    if(used!=count || !ql_dx12_native_wide_root_valid(root->NumParameters,used,entries))goto failed;
    *output=entries;*entry_count=used;return S_OK;
failed:
    HeapFree(GetProcessHeap(),0,entries);return status;
}

/* Preserve table definitions until shader projection selects their physical
 * descriptor shape, including arrays backed by a single descriptor. */
static BOOL root_has_descriptor_tables(const D3D12DDI_ROOT_SIGNATURE *root){
    for(UINT i=0;i<root->NumParameters;++i)if(root->pRootParameters[i].ParameterType==D3D12DDI_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE)return TRUE;
    return FALSE;
}

static SIZE_T APIENTRY root_size(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_ROOT_SIGNATURE_0001 *args)
{
    if(!args)return 0;
    const D3D12DDIARG_CREATE_ROOT_SIGNATURE_0001 snapshot=*args;
    D3D12DDI_ROOT_SIGNATURE root;QLDX12_ROOT_PLAN plan;UINT64 cookie;
    if(!normalized_root(&snapshot,&root,&plan)||root_has_descriptor_tables(&root)){
        QLDX12_WIDE_ROOT_ENTRY *entries=NULL;UINT count=0;
        if(FAILED(snapshot_wide_root(&snapshot,&root,&entries,&count)))return 0;
        HeapFree(GetProcessHeap(),0,entries);
    }
    return SUCCEEDED(ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&cookie))?QLDX12_NATIVE_STORAGE_BYTES:0;
}

static HRESULT APIENTRY root_create(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_ROOT_SIGNATURE_0001 *args,D3D12DDI_HROOTSIGNATURE handle)
{
    if(!args)return E_INVALIDARG;
    const D3D12DDIARG_CREATE_ROOT_SIGNATURE_0001 snapshot=*args;
    D3D12DDI_ROOT_SIGNATURE root;QLDX12_ROOT_PLAN plan;QLDX12_WIDE_ROOT_ENTRY *wide=NULL;UINT count=0;
    UINT64 device_cookie,cookie;HRESULT status=E_INVALIDARG;
    if(!normalized_root(&snapshot,&root,&plan)||root_has_descriptor_tables(&root)){
        status=snapshot_wide_root(&snapshot,&root,&wide,&count);
        if(FAILED(status))return status;
    }
    if(!ql_dx12_native_storage_disjoint(handle.pDrvPrivate,QLDX12_NATIVE_STORAGE_BYTES,args,sizeof(*args)) ||
       !ql_dx12_native_storage_disjoint(handle.pDrvPrivate,QLDX12_NATIVE_STORAGE_BYTES,snapshot.pRootSignature,sizeof(root)) ||
       (root.NumParameters && !ql_dx12_native_storage_disjoint(handle.pDrvPrivate,QLDX12_NATIVE_STORAGE_BYTES,root.pRootParameters,(SIZE_T)root.NumParameters*sizeof(*root.pRootParameters))) ||
       (root.NumStaticSamplers && !ql_dx12_native_storage_disjoint(handle.pDrvPrivate,QLDX12_NATIVE_STORAGE_BYTES,root.pStaticSamplers,(SIZE_T)root.NumStaticSamplers*sizeof(*root.pStaticSamplers)))){status=E_INVALIDARG;goto done;}
    for(UINT i=0;i<root.NumParameters;++i){const D3D12DDI_ROOT_PARAMETER p=root.pRootParameters[i];
        if(p.ParameterType==D3D12DDI_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE && !ql_dx12_native_storage_disjoint(handle.pDrvPrivate,QLDX12_NATIVE_STORAGE_BYTES,p.DescriptorTable.pDescriptorRanges,(SIZE_T)p.DescriptorTable.NumDescriptorRanges*sizeof(D3D12DDI_DESCRIPTOR_RANGE))){status=E_INVALIDARG;goto done;}
    }
    status=ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&device_cookie);
    if(FAILED(status))goto done;
    status=wide?ql_dx12_native_root_create_wide((uintptr_t)device.pDrvPrivate,device_cookie,(uintptr_t)handle.pDrvPrivate,root.Flags,root.NumParameters,count,wide,&cookie):
        ql_dx12_native_root_create_plan((uintptr_t)device.pDrvPrivate,device_cookie,(uintptr_t)handle.pDrvPrivate,root.Flags,&plan,&cookie);
    if(SUCCEEDED(status))ql_dx12_native_write_cookie(handle.pDrvPrivate,cookie);
done:
    if(wide)HeapFree(GetProcessHeap(),0,wide);return status;
}

static HRESULT APIENTRY root_retire(D3D12DDI_HDEVICE device, D3D12DDI_HROOTSIGNATURE root)
{
    uint64_t device_cookie, root_cookie;
    HRESULT status = ql_dx12_native_cookie_for(device.pDrvPrivate,
        QLDX12_NATIVE_KIND_DEVICE, &device_cookie);

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_cookie_for(root.pDrvPrivate,
            QLDX12_NATIVE_KIND_ROOT_SIGNATURE, &root_cookie);
    }

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_root_retire((uintptr_t)device.pDrvPrivate,
            device_cookie, (uintptr_t)root.pDrvPrivate, root_cookie);
    }

    if (SUCCEEDED(status)) {
        ql_dx12_native_write_cookie(root.pDrvPrivate, 0);
    }

    return status;
}

static void APIENTRY root_destroy(D3D12DDI_HDEVICE device, D3D12DDI_HROOTSIGNATURE root)
{
    HRESULT status = root_retire(device, root);

    if (FAILED(status)) {
        ql_dx12_native_device_error(device, status);
    }
}

/* The signature namespace is the genuine R0 deprecated structure. Stream was
 * introduced in a later interface and is not read as part of this contract. */
static BOOL snapshot_signature(const D3D12DDIARG_SIGNATURE_ENTRY *source, UINT count,
    QL_SHADER_NATIVE_SIGNATURE *output)
{
    UINT index;

    if (count > QL_SHADER_NATIVE_SIGNATURE_LIMIT || (count && !source)) {
        return FALSE;
    }

    for (index = 0; index < count; ++index) {
        D3D12DDIARG_SIGNATURE_ENTRY entry = source[index];
        // Minimum precision is a lower bound. This backend uses full32-bit
        // values,including when optional native min-precision support is absent.
        const UINT precision=(UINT)entry.MinPrecision;
        UINT kind=(UINT)entry.RegisterComponentType;
        /* R0 may omit component type on signature entries (SV_Position, SV_VertexID, SV_Target, etc.). */
        if (kind == D3D10_SB_REGISTER_COMPONENT_UNKNOWN) {
            if (entry.SystemValue == D3D10_SB_NAME_VERTEX_ID ||
                entry.SystemValue == D3D10_SB_NAME_INSTANCE_ID ||
                entry.SystemValue == D3D10_SB_NAME_PRIMITIVE_ID ||
                entry.SystemValue == D3D10_SB_NAME_RENDER_TARGET_ARRAY_INDEX ||
                entry.SystemValue == D3D10_SB_NAME_VIEWPORT_ARRAY_INDEX ||
                entry.SystemValue == D3D10_SB_NAME_IS_FRONT_FACE ||
                entry.SystemValue == D3D10_SB_NAME_SAMPLE_INDEX)
                kind = QL_SHADER_NATIVE_COMPONENT_UINT;
            else
                kind = QL_SHADER_NATIVE_COMPONENT_FLOAT;
        }
        if(precision!=0 && !((precision==1 || precision==2)?kind==QL_SHADER_NATIVE_COMPONENT_FLOAT:
            precision==4?kind==QL_SHADER_NATIVE_COMPONENT_SINT:precision==5 && kind==QL_SHADER_NATIVE_COMPONENT_UINT))return FALSE;
        output[index].system_value = (UINT)entry.SystemValue;
        output[index].register_index = entry.Register;
        output[index].mask = entry.Mask;
        output[index].component_type = kind;
        output[index].minimum_precision = QL_SHADER_NATIVE_PRECISION_DEFAULT;
    }

    return TRUE;
}

static BOOL snapshot_request(const UINT *code, const D3D12DDIARG_STAGE_IO_SIGNATURES *signatures,
    UINT expected_stage, QL_SHADER_NATIVE_REQUEST *request,
    QL_SHADER_NATIVE_SIGNATURE *inputs, QL_SHADER_NATIVE_SIGNATURE *outputs,
    D3D12DDIARG_STAGE_IO_SIGNATURES *snapshot)
{
    UINT count = 0, stage = UINT_MAX;

    if (!ql_dx12_shader_code_probe(code, &stage, &count)) {
        return FALSE;
    }

    if (count < QL_SHADER_NATIVE_TOKEN_MINIMUM || count > QL_SHADER_NATIVE_TOKEN_LIMIT ||
        stage == UINT_MAX || (expected_stage != UINT_MAX && stage != expected_stage)) {
        return FALSE;
    }

    memset(snapshot, 0, sizeof(*snapshot));

    if (signatures) {
        *snapshot = *signatures;
    }

    if ((stage == QLDX12_NS_STAGE_VERTEX || stage == QLDX12_NS_STAGE_PIXEL || stage==QLDX12_NS_STAGE_GEOMETRY || stage==QLDX12_NS_STAGE_HULL || stage==QLDX12_NS_STAGE_DOMAIN) && !signatures) {
        return FALSE;
    }

    if (stage == QLDX12_NS_STAGE_COMPUTE &&
        (snapshot->NumInputSignatureEntries || snapshot->NumOutputSignatureEntries)) {
        return FALSE;
    }

    if (!snapshot_signature(snapshot->pInputSignatureDeprecated,
            snapshot->NumInputSignatureEntries, inputs) ||
        !snapshot_signature(snapshot->pOutputSignatureDeprecated,
            snapshot->NumOutputSignatureEntries, outputs)) {
        return FALSE;
    }

    if(stage==QLDX12_NS_STAGE_PIXEL && snapshot->NumOutputSignatureEntries){
        if(snapshot->NumOutputSignatureEntries>10)return FALSE;
        for(UINT i=0;i<snapshot->NumOutputSignatureEntries;++i){const QL_SHADER_NATIVE_SIGNATURE *p=&outputs[i];
            const BOOL implicit=p->system_value==QL_SHADER_NATIVE_SYSTEM_NONE && p->register_index==UINT_MAX && p->mask==1 && (p->component_type==QL_SHADER_NATIVE_COMPONENT_UINT || p->component_type==QL_SHADER_NATIVE_COMPONENT_FLOAT);
            if(p->system_value!=QL_SHADER_NATIVE_SYSTEM_NONE || (!implicit && p->register_index>=8) ||
                !(p->mask==1 || p->mask==3 || p->mask==7 || p->mask==15) || (p->component_type!=QL_SHADER_NATIVE_COMPONENT_FLOAT && p->component_type!=QL_SHADER_NATIVE_COMPONENT_UINT && p->component_type!=QL_SHADER_NATIVE_COMPONENT_SINT) || p->minimum_precision!=QL_SHADER_NATIVE_PRECISION_DEFAULT)return FALSE;
            for(UINT j=0;j<i;++j)if(outputs[j].register_index==p->register_index && (!implicit || outputs[j].component_type==p->component_type))return FALSE;
        }
    }

    memset(request, 0, sizeof(*request));
    request->version = QL_SHADER_NATIVE_VERSION;
    request->bytes = sizeof(*request);
    request->stage = stage;
    request->token_count = count;
    request->input_count = snapshot->NumInputSignatureEntries;
    request->output_count = snapshot->NumOutputSignatureEntries;
    request->tokens = code;
    request->inputs = inputs;
    request->outputs = outputs;
    return TRUE;
}

static BOOL shader_storage_disjoint(void *storage, const UINT *code,
    const QL_SHADER_NATIVE_REQUEST *request,
    const D3D12DDIARG_STAGE_IO_SIGNATURES *signatures,
    const D3D12DDIARG_STAGE_IO_SIGNATURES *snapshot)
{
    return ql_dx12_native_storage_disjoint(storage, QLDX12_NATIVE_STORAGE_BYTES,
            code, (SIZE_T)request->token_count * sizeof(UINT)) &&
        (!signatures || ql_dx12_native_storage_disjoint(storage,
            QLDX12_NATIVE_STORAGE_BYTES, signatures, sizeof(*signatures))) &&
        (!request->input_count || ql_dx12_native_storage_disjoint(storage,
            QLDX12_NATIVE_STORAGE_BYTES, snapshot->pInputSignatureDeprecated,
            (SIZE_T)request->input_count * sizeof(D3D12DDIARG_SIGNATURE_ENTRY))) &&
        (!request->output_count || ql_dx12_native_storage_disjoint(storage,
            QLDX12_NATIVE_STORAGE_BYTES, snapshot->pOutputSignatureDeprecated,
            (SIZE_T)request->output_count * sizeof(D3D12DDIARG_SIGNATURE_ENTRY)));
}

static SIZE_T shader_size_kind(D3D12DDI_HDEVICE device, const UINT *code,
    D3D12DDI_HROOTSIGNATURE root, const D3D12DDIARG_STAGE_IO_SIGNATURES *signatures, UINT expected_stage)
{
    QL_SHADER_NATIVE_SIGNATURE inputs[QL_SHADER_NATIVE_SIGNATURE_LIMIT];
    QL_SHADER_NATIVE_SIGNATURE outputs[QL_SHADER_NATIVE_SIGNATURE_LIMIT];
    QL_SHADER_NATIVE_REQUEST request;
    D3D12DDIARG_STAGE_IO_SIGNATURES snapshot;
    uint64_t device_cookie, root_cookie;

    if (!snapshot_request(code, signatures, expected_stage, &request, inputs, outputs, &snapshot) ||
        (expected_stage == UINT_MAX && (request.stage == QLDX12_NS_STAGE_PIXEL || request.stage==QLDX12_NS_STAGE_HULL || request.stage==QLDX12_NS_STAGE_DOMAIN)) ||
        FAILED(ql_dx12_native_cookie_for(device.pDrvPrivate,
            QLDX12_NATIVE_KIND_DEVICE, &device_cookie)) ||
        FAILED(ql_dx12_native_cookie_for(root.pDrvPrivate,
            QLDX12_NATIVE_KIND_ROOT_SIGNATURE, &root_cookie))) {
        return 0;
    }

    return ql_dx12_native_shader_size((uintptr_t)device.pDrvPrivate, device_cookie,
        (uintptr_t)root.pDrvPrivate, root_cookie, request.stage);
}

static SIZE_T APIENTRY shader_size(D3D12DDI_HDEVICE device, const UINT *code,
    D3D12DDI_HROOTSIGNATURE root, const D3D12DDIARG_STAGE_IO_SIGNATURES *signatures)
{
    return shader_size_kind(device, code, root, signatures, UINT_MAX);
}
static SIZE_T APIENTRY pixel_size(D3D12DDI_HDEVICE device, const UINT *code,
    D3D12DDI_HROOTSIGNATURE root, const D3D12DDIARG_STAGE_IO_SIGNATURES *signatures)
{
    return shader_size_kind(device, code, root, signatures, QLDX12_NS_STAGE_PIXEL);
}
SIZE_T APIENTRY ql_dx12_native_public_shader_size(D3D12DDI_HDEVICE device,const UINT *code,
    D3D12DDI_HROOTSIGNATURE root,const D3D12DDIARG_STAGE_IO_SIGNATURES *signatures)
{
    UINT stage=UINT_MAX;
    const UINT expected=ql_dx12_shader_code_probe(code,&stage,NULL) && stage==QLDX12_NS_STAGE_PIXEL?QLDX12_NS_STAGE_PIXEL:UINT_MAX;
    return shader_size_kind(device,code,root,signatures,expected);
}
static HRESULT begin_shader_notification(D3D12DDI_HDEVICE device,
    QLDX12_NATIVE_CALLBACK_LEASE *lease)
{
    uint64_t cookie;
    HRESULT status = ql_dx12_native_cookie_for(device.pDrvPrivate,
        QLDX12_NATIVE_KIND_DEVICE, &cookie);

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_callback_begin((uintptr_t)device.pDrvPrivate, cookie, lease);
    }

    return status;
}
static void finish_shader_notification(QLDX12_NATIVE_CALLBACK_LEASE *lease, HRESULT status)
{
    if (FAILED(status)) {
        ql_dx12_native_error_with_lease(lease, status);
    } else {
        ql_dx12_native_callback_end(lease);
    }
}

static HRESULT create_shader(D3D12DDI_HDEVICE device, const UINT *code,
    D3D12DDI_HROOTSIGNATURE root, D3D12DDI_HSHADER shader,
    const D3D12DDIARG_STAGE_IO_SIGNATURES *signatures, D3D12DDI_CREATE_SHADER_FLAGS flags,
    UINT expected_stage)
{
    QL_SHADER_NATIVE_SIGNATURE inputs[QL_SHADER_NATIVE_SIGNATURE_LIMIT];
    QL_SHADER_NATIVE_SIGNATURE outputs[QL_SHADER_NATIVE_SIGNATURE_LIMIT];
    QL_SHADER_NATIVE_REQUEST request;
    D3D12DDIARG_STAGE_IO_SIGNATURES snapshot;
    uint64_t device_cookie, root_cookie, shader_cookie;
    HRESULT status;

    if (flags != D3D12DDI_CREATE_SHADER_FLAG_NONE ||
        !snapshot_request(code, signatures, expected_stage, &request, inputs, outputs, &snapshot) ||
        !shader_storage_disjoint(shader.pDrvPrivate, code, &request, signatures, &snapshot)) {
        return E_INVALIDARG;
    }

    status = ql_dx12_native_cookie_for(device.pDrvPrivate,
        QLDX12_NATIVE_KIND_DEVICE, &device_cookie);

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_cookie_for(root.pDrvPrivate,
            QLDX12_NATIVE_KIND_ROOT_SIGNATURE, &root_cookie);
    }

    UINT vertex_inputs[32]={0};
    if(request.stage==QLDX12_NS_STAGE_VERTEX) {
        for(UINT i=0;i<request.input_count;++i)if(inputs[i].system_value==QL_SHADER_NATIVE_SYSTEM_NONE) {
            if(inputs[i].register_index>=32)return E_INVALIDARG;
            vertex_inputs[inputs[i].register_index]=(inputs[i].component_type<<8)|inputs[i].mask;
        }
    }
    if (SUCCEEDED(status)) {
        status = ql_dx12_native_shader_create((uintptr_t)device.pDrvPrivate, device_cookie,
            (uintptr_t)root.pDrvPrivate, root_cookie, (uintptr_t)shader.pDrvPrivate,
            request.stage, (uintptr_t)&request, vertex_inputs, &shader_cookie);
    }

    if (SUCCEEDED(status)) {
        ql_dx12_native_write_cookie(shader.pDrvPrivate, shader_cookie);
    }

    return status;
}

static void create_shader_notify(D3D12DDI_HDEVICE device, const UINT *code,
    D3D12DDI_HROOTSIGNATURE root, D3D12DDI_HSHADER shader,
    const D3D12DDIARG_STAGE_IO_SIGNATURES *signatures, D3D12DDI_CREATE_SHADER_FLAGS flags,
    UINT stage)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    HRESULT status = begin_shader_notification(device, &lease);

    if (FAILED(status)) {
        return;
    }

    status = create_shader(device, code, root, shader, signatures, flags, stage);
    finish_shader_notification(&lease, status);
}
static void APIENTRY vertex_create(D3D12DDI_HDEVICE device, const UINT *code,
    D3D12DDI_HROOTSIGNATURE root, D3D12DDI_HSHADER shader,
    const D3D12DDIARG_STAGE_IO_SIGNATURES *signatures, D3D12DDI_CREATE_SHADER_FLAGS flags)
{
    create_shader_notify(device, code, root, shader, signatures, flags, QLDX12_NS_STAGE_VERTEX);
}
static void APIENTRY geometry_create(D3D12DDI_HDEVICE device,const UINT *code,D3D12DDI_HROOTSIGNATURE root,D3D12DDI_HSHADER shader,const D3D12DDIARG_STAGE_IO_SIGNATURES *signatures,D3D12DDI_CREATE_SHADER_FLAGS flags)
{create_shader_notify(device,code,root,shader,signatures,flags,QLDX12_NS_STAGE_GEOMETRY);}
static BOOL tessellation_request(const UINT *code,const D3D12DDIARG_TESSELLATION_IO_SIGNATURES *signatures,UINT stage,
 QL_SHADER_NATIVE_REQUEST *request,QL_SHADER_NATIVE_SIGNATURE inputs[QL_SHADER_NATIVE_SIGNATURE_LIMIT],QL_SHADER_NATIVE_SIGNATURE outputs[QL_SHADER_NATIVE_SIGNATURE_LIMIT],QL_SHADER_NATIVE_SIGNATURE patches[QL_SHADER_NATIVE_SIGNATURE_LIMIT],D3D12DDIARG_TESSELLATION_IO_SIGNATURES *snapshot)
{
 if(!signatures)return FALSE;
 *snapshot=*signatures;
 D3D12DDIARG_STAGE_IO_SIGNATURES ordinary={0},copied={0};
 ordinary.pInputSignatureDeprecated=snapshot->pInputSignatureDeprecated;ordinary.NumInputSignatureEntries=snapshot->NumInputSignatureEntries;
 ordinary.pOutputSignatureDeprecated=snapshot->pOutputSignatureDeprecated;ordinary.NumOutputSignatureEntries=snapshot->NumOutputSignatureEntries;
 if(!snapshot_request(code,&ordinary,stage,request,inputs,outputs,&copied) || (request->stage!=QLDX12_NS_STAGE_HULL && request->stage!=QLDX12_NS_STAGE_DOMAIN) || !snapshot_signature(snapshot->pPatchConstantSignatureDeprecated,snapshot->NumPatchConstantSignatureEntries,patches))return FALSE;
 request->patch_count=snapshot->NumPatchConstantSignatureEntries;request->patches=patches;return TRUE;
}
static SIZE_T APIENTRY tessellation_size(D3D12DDI_HDEVICE device,const UINT *code,D3D12DDI_HROOTSIGNATURE root,const D3D12DDIARG_TESSELLATION_IO_SIGNATURES *signatures)
{
 QL_SHADER_NATIVE_SIGNATURE inputs[QL_SHADER_NATIVE_SIGNATURE_LIMIT],outputs[QL_SHADER_NATIVE_SIGNATURE_LIMIT],patches[QL_SHADER_NATIVE_SIGNATURE_LIMIT];QL_SHADER_NATIVE_REQUEST request;D3D12DDIARG_TESSELLATION_IO_SIGNATURES snapshot;uint64_t dc,rc;
 if(!tessellation_request(code,signatures,UINT_MAX,&request,inputs,outputs,patches,&snapshot) || FAILED(ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&dc)) || FAILED(ql_dx12_native_cookie_for(root.pDrvPrivate,QLDX12_NATIVE_KIND_ROOT_SIGNATURE,&rc)))return 0;
 return ql_dx12_native_shader_size((uintptr_t)device.pDrvPrivate,dc,(uintptr_t)root.pDrvPrivate,rc,request.stage);
}
static void tessellation_create(D3D12DDI_HDEVICE device,const UINT *code,D3D12DDI_HROOTSIGNATURE root,D3D12DDI_HSHADER shader,const D3D12DDIARG_TESSELLATION_IO_SIGNATURES *signatures,D3D12DDI_CREATE_SHADER_FLAGS flags,UINT stage)
{
 QLDX12_NATIVE_CALLBACK_LEASE lease={0};HRESULT status=begin_shader_notification(device,&lease);if(FAILED(status))return;
 QL_SHADER_NATIVE_SIGNATURE inputs[QL_SHADER_NATIVE_SIGNATURE_LIMIT],outputs[QL_SHADER_NATIVE_SIGNATURE_LIMIT],patches[QL_SHADER_NATIVE_SIGNATURE_LIMIT];QL_SHADER_NATIVE_REQUEST request;D3D12DDIARG_TESSELLATION_IO_SIGNATURES snapshot;uint64_t dc=0,rc=0,sc=0;UINT vertex_inputs[32]={0};
 if(flags!=D3D12DDI_CREATE_SHADER_FLAG_NONE || !tessellation_request(code,signatures,stage,&request,inputs,outputs,patches,&snapshot))status=E_INVALIDARG;
 if(SUCCEEDED(status) && (!ql_dx12_native_storage_disjoint(shader.pDrvPrivate,QLDX12_NATIVE_STORAGE_BYTES,code,(SIZE_T)request.token_count*sizeof(UINT)) || !ql_dx12_native_storage_disjoint(shader.pDrvPrivate,QLDX12_NATIVE_STORAGE_BYTES,signatures,sizeof(*signatures)) ||
 (request.input_count && !ql_dx12_native_storage_disjoint(shader.pDrvPrivate,QLDX12_NATIVE_STORAGE_BYTES,snapshot.pInputSignatureDeprecated,(SIZE_T)request.input_count*sizeof(D3D12DDIARG_SIGNATURE_ENTRY))) ||
 (request.output_count && !ql_dx12_native_storage_disjoint(shader.pDrvPrivate,QLDX12_NATIVE_STORAGE_BYTES,snapshot.pOutputSignatureDeprecated,(SIZE_T)request.output_count*sizeof(D3D12DDIARG_SIGNATURE_ENTRY))) ||
 (request.patch_count && !ql_dx12_native_storage_disjoint(shader.pDrvPrivate,QLDX12_NATIVE_STORAGE_BYTES,snapshot.pPatchConstantSignatureDeprecated,(SIZE_T)request.patch_count*sizeof(D3D12DDIARG_SIGNATURE_ENTRY)))))status=E_INVALIDARG;
 if(SUCCEEDED(status))status=ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&dc);
 if(SUCCEEDED(status))status=ql_dx12_native_cookie_for(root.pDrvPrivate,QLDX12_NATIVE_KIND_ROOT_SIGNATURE,&rc);
 if(SUCCEEDED(status))status=ql_dx12_native_shader_create((uintptr_t)device.pDrvPrivate,dc,(uintptr_t)root.pDrvPrivate,rc,(uintptr_t)shader.pDrvPrivate,stage,(uintptr_t)&request,vertex_inputs,&sc);
 if(SUCCEEDED(status))ql_dx12_native_write_cookie(shader.pDrvPrivate,sc);
 finish_shader_notification(&lease,status);
}
static void APIENTRY hull_create(D3D12DDI_HDEVICE device,const UINT *code,D3D12DDI_HROOTSIGNATURE root,D3D12DDI_HSHADER shader,const D3D12DDIARG_TESSELLATION_IO_SIGNATURES *signatures,D3D12DDI_CREATE_SHADER_FLAGS flags)
{tessellation_create(device,code,root,shader,signatures,flags,QLDX12_NS_STAGE_HULL);}
static void APIENTRY domain_create(D3D12DDI_HDEVICE device,const UINT *code,D3D12DDI_HROOTSIGNATURE root,D3D12DDI_HSHADER shader,const D3D12DDIARG_TESSELLATION_IO_SIGNATURES *signatures,D3D12DDI_CREATE_SHADER_FLAGS flags)
{tessellation_create(device,code,root,shader,signatures,flags,QLDX12_NS_STAGE_DOMAIN);}
HRESULT ql_dx12_native_shader_create_stream_output(uintptr_t,UINT64,uintptr_t,UINT64,uintptr_t,uintptr_t,const QL_SHADER_NATIVE_SO_PLAN*,UINT64*);
static BOOL stream_output_plan(const D3D12DDIARG_CREATE_GEOMETRY_SHADER_WITH_STREAM_OUTPUT *args,QL_SHADER_NATIVE_SO_PLAN *plan)
{
 if(!args || !args->pShaderCode || !args->NumEntries || args->NumEntries>32 || !args->pOutputStreamDecl || !args->NumStrides || args->NumStrides>4 || !args->BufferStridesInBytes || (args->RasterizedStream!=0 && args->RasterizedStream!=UINT_MAX))return FALSE;
 ZeroMemory(plan,sizeof(*plan));plan->version=1;plan->bytes=sizeof(*plan);plan->count=args->NumEntries;plan->rasterized_stream=args->RasterizedStream;
 CopyMemory(plan->strides,args->BufferStridesInBytes,args->NumStrides*sizeof(UINT));UINT bytes[4]={0},captured_slots=0,slot_streams[4]={UINT_MAX,UINT_MAX,UINT_MAX,UINT_MAX};
 for(UINT i=0;i<plan->count;++i){D3D12DDIARG_STREAM_OUTPUT_DECLARATION_ENTRY e=args->pOutputStreamDecl[i];
  if(e.Stream>=4 || e.OutputSlot>=args->NumStrides || (e.RegisterIndex>=32 && e.RegisterIndex!=UINT_MAX) || !e.RegisterMask || (e.RegisterMask&~15u))return FALSE;
  if(slot_streams[e.OutputSlot]!=UINT_MAX && slot_streams[e.OutputSlot]!=e.Stream)return FALSE;slot_streams[e.OutputSlot]=e.Stream;
  if(e.RegisterIndex!=UINT_MAX)captured_slots|=1u<<e.OutputSlot;
  plan->elements[i]=(QL_SHADER_NATIVE_SO_ELEMENT){e.RegisterIndex,e.RegisterMask,e.OutputSlot,e.Stream};for(UINT mask=e.RegisterMask;mask;mask>>=1)bytes[e.OutputSlot]+=4*(mask&1);
 }
 for(UINT i=0;i<4;++i)if(bytes[i]?(plan->strides[i]<bytes[i] || plan->strides[i]>512 || plan->strides[i]%4 || !(captured_slots&(1u<<i))):plan->strides[i]!=0)return FALSE;
 return TRUE;
}
static SIZE_T APIENTRY geometry_so_size(D3D12DDI_HDEVICE device,const D3D12DDIARG_CREATE_GEOMETRY_SHADER_WITH_STREAM_OUTPUT *args,const D3D12DDIARG_STAGE_IO_SIGNATURES *signatures)
{QL_SHADER_NATIVE_SO_PLAN plan;if(!stream_output_plan(args,&plan))return 0;return shader_size_kind(device,args->pShaderCode,args->hRootSignature,signatures,QLDX12_NS_STAGE_GEOMETRY);}
static void APIENTRY geometry_so_create(D3D12DDI_HDEVICE device,const D3D12DDIARG_CREATE_GEOMETRY_SHADER_WITH_STREAM_OUTPUT *args,D3D12DDI_HSHADER shader,const D3D12DDIARG_STAGE_IO_SIGNATURES *signatures,D3D12DDI_CREATE_SHADER_FLAGS flags)
{
 QLDX12_NATIVE_CALLBACK_LEASE lease={0};HRESULT status=begin_shader_notification(device,&lease);if(FAILED(status))return;
 QL_SHADER_NATIVE_SO_PLAN plan;QL_SHADER_NATIVE_REQUEST request;QL_SHADER_NATIVE_SIGNATURE inputs[QL_SHADER_NATIVE_SIGNATURE_LIMIT],outputs[QL_SHADER_NATIVE_SIGNATURE_LIMIT];D3D12DDIARG_STAGE_IO_SIGNATURES snapshot;UINT64 dc=0,rc=0,sc=0;
 if(flags!=D3D12DDI_CREATE_SHADER_FLAG_NONE || !stream_output_plan(args,&plan) || !snapshot_request(args->pShaderCode,signatures,QLDX12_NS_STAGE_GEOMETRY,&request,inputs,outputs,&snapshot) || !shader_storage_disjoint(shader.pDrvPrivate,args->pShaderCode,&request,signatures,&snapshot)){finish_shader_notification(&lease,E_INVALIDARG);return;}
 status=ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&dc);
 if(SUCCEEDED(status))status=ql_dx12_native_cookie_for(args->hRootSignature.pDrvPrivate,QLDX12_NATIVE_KIND_ROOT_SIGNATURE,&rc);
 if(SUCCEEDED(status))status=ql_dx12_native_shader_create_stream_output((uintptr_t)device.pDrvPrivate,dc,(uintptr_t)args->hRootSignature.pDrvPrivate,rc,(uintptr_t)shader.pDrvPrivate,(uintptr_t)&request,&plan,&sc);
 if(SUCCEEDED(status))ql_dx12_native_write_cookie(shader.pDrvPrivate,sc);finish_shader_notification(&lease,status);
}
void ql_dx12_native_geometry_shader_callbacks(D3D12DDI_DEVICE_FUNCS_CORE_0003 *core)
{core->pfnCalcPrivateGeometryShaderWithStreamOutput=geometry_so_size;core->pfnCreateGeometryShaderWithStreamOutput=geometry_so_create;core->pfnCreateGeometryShader=geometry_create;core->pfnCalcPrivateTessellationShaderSize=tessellation_size;core->pfnCreateHullShader=hull_create;core->pfnCreateDomainShader=domain_create;}

static void APIENTRY compute_create(D3D12DDI_HDEVICE device, const UINT *code,
    D3D12DDI_HROOTSIGNATURE root, D3D12DDI_HSHADER shader, D3D12DDI_CREATE_SHADER_FLAGS flags)
{
    create_shader_notify(device, code, root, shader, NULL, flags, QLDX12_NS_STAGE_COMPUTE);
}
static void APIENTRY pixel_create(D3D12DDI_HDEVICE device, const UINT *code,
    D3D12DDI_HROOTSIGNATURE root, D3D12DDI_HSHADER shader,
    const D3D12DDIARG_STAGE_IO_SIGNATURES *signatures, D3D12DDI_CREATE_SHADER_FLAGS flags)
{
    create_shader_notify(device, code, root, shader, signatures, flags, QLDX12_NS_STAGE_PIXEL);
}

static HRESULT APIENTRY shader_retire(D3D12DDI_HDEVICE device, D3D12DDI_HSHADER shader)
{
    uint64_t device_cookie, shader_cookie;
    HRESULT status = ql_dx12_native_cookie_for(device.pDrvPrivate,
        QLDX12_NATIVE_KIND_DEVICE, &device_cookie);

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_cookie_for(shader.pDrvPrivate,
            QLDX12_NATIVE_KIND_SHADER, &shader_cookie);
    }

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_shader_retire((uintptr_t)device.pDrvPrivate,
            device_cookie, (uintptr_t)shader.pDrvPrivate, shader_cookie);
    }

    if (SUCCEEDED(status)) {
        ql_dx12_native_write_cookie(shader.pDrvPrivate, 0);
    }

    return status;
}

static void APIENTRY shader_destroy(D3D12DDI_HDEVICE device, D3D12DDI_HSHADER shader)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    HRESULT status = begin_shader_notification(device, &lease);

    if (FAILED(status)) {
        return;
    }

    status = shader_retire(device, shader);
    finish_shader_notification(&lease, status);
}

/* The immutable local request and root lease outlive both compile-copy calls.
 * All compiler-owned output is released by its loader before returning. */
/* Raw buffer table elements use the same compiler device-address binding as
 * root SRVs/UAVs. The command list resolves the descriptor at submission. */
static QL_SHADER_NATIVE_RESOURCE_BINDING compiler_binding(const QLDX12_ROOT_PARAMETER *p)
{
    const BOOL address_table = p->kind == 6 || p->kind == 7;
    return (QL_SHADER_NATIVE_RESOURCE_BINDING){
        address_table ? p->kind - 3 : p->kind, p->register_index, p->space,
        p->kind >= 5 ? 0 : p->words, p->visibility, p->offset
    };
}

static QL_SHADER_NATIVE_RESOURCE_BINDING compiler_root_binding(const QLDX12_ROOT_PLAN *root,UINT index){const QLDX12_ROOT_PARAMETER *p=&root->parameters[index];if(p->kind==13)return (QL_SHADER_NATIVE_RESOURCE_BINDING){QL_SHADER_NATIVE_BINDING_UAV_ARRAY,p->register_index,p->space,root->range_counts[index],p->visibility,index};if(p->kind==12)return (QL_SHADER_NATIVE_RESOURCE_BINDING){QL_SHADER_NATIVE_BINDING_CBV_ARRAY,p->register_index,p->space,root->range_counts[index],p->visibility,index};if(p->kind==11)return (QL_SHADER_NATIVE_RESOURCE_BINDING){QL_SHADER_NATIVE_BINDING_SAMPLER,p->register_index,p->space,0,p->visibility,index};if(p->kind==9 || p->kind==10)return (QL_SHADER_NATIVE_RESOURCE_BINDING){p->kind==9?QL_SHADER_NATIVE_BINDING_IMAGE_ARRAY:QL_SHADER_NATIVE_BINDING_SAMPLER_ARRAY,p->register_index,p->space,root->range_counts[index],p->visibility,index};return compiler_binding(p);}

static HRESULT compile_bound_root_copy(const QL_SHADER_NATIVE_REQUEST *request,const QLDX12_ROOT_PLAN *root,void *output,SIZE_T capacity,SIZE_T *required,QL_SHADER_NATIVE_BINDING_REQUIREMENTS *requirements,QL_SHADER_NATIVE_IO_REQUIREMENTS *io,UINT16 *strides)
{
    if(!root || root->count>64 || root->words>64)return E_INVALIDARG;
    if(request->stage==QL_SHADER_STAGE_VERTEX || request->stage==QL_SHADER_STAGE_PIXEL) {
        QL_SHADER_NATIVE_BINDING_PLAN bindings={0};bindings.count=root->count;bindings.words=root->words;bindings.descriptors=root->descriptors;
        for(UINT i=0;i<root->count;++i){bindings.bindings[i]=compiler_root_binding(root,i);}
        const HRESULT status=ql_dx12_shader_native_try_stage_io_copy(request,&bindings,io,strides,output,capacity,required);
        if(status!=S_FALSE){
            if(status==S_OK || status==QLDX12_MORE_DATA)memcpy(requirements->resource_bytes,io->resource_bytes,sizeof(io->resource_bytes));
            return status;
        }
    }
    if(!root->count)return ql_dx12_shader_native_compile_copy(request,output,capacity,required);
    BOOL tables=FALSE;for(UINT i=0;i<root->count;++i)if(root->parameters[i].kind==5)tables=TRUE;
    if(root->descriptors || tables) {
        QL_SHADER_NATIVE_BINDING_PLAN plan={0};plan.count=root->count;plan.words=root->words;plan.descriptors=root->descriptors;
        for(UINT i=0;i<root->count;++i){plan.bindings[i]=compiler_root_binding(root,i);}
        return ql_dx12_shader_native_compile_bindings_copy(request,&plan,requirements,strides,output,capacity,required);
    }
    QL_SHADER_NATIVE_CONSTANT_PLAN plan={0};plan.count=root->count;plan.words=root->words;
    for(UINT i=0;i<root->count;++i) {
        const QLDX12_ROOT_PARAMETER *p=&root->parameters[i];
        plan.bindings[i]=(QL_SHADER_NATIVE_CONSTANT_BINDING){p->register_index,p->space,p->words,p->visibility,p->offset};
    }
    return ql_dx12_shader_native_compile_constants_copy(request,&plan,output,capacity,required);
}
/* Unused sampler tables consume a D3D root slot but no shader address words.
 * Preserve public root indices when translating the remaining bindings. */
static HRESULT compile_unsampled_root_copy(const QL_SHADER_NATIVE_REQUEST *request,const QLDX12_ROOT_PLAN *root,
    void *output,SIZE_T capacity,SIZE_T *required,QL_SHADER_NATIVE_BINDING_REQUIREMENTS *requirements,
    QL_SHADER_NATIVE_IO_REQUIREMENTS *io,UINT16 *strides)
{
    if(!root || root->count>64)return E_INVALIDARG;
    QLDX12_ROOT_PLAN filtered=*root;
    UINT original[64],count=0;
    for(UINT i=0;i<root->count;++i) {
        if(root->parameters[i].kind==8 || root->parameters[i].kind==11)continue;
        original[count]=i;
        filtered.parameters[count++]=root->parameters[i];
    }
    if(count==root->count)
        return compile_bound_root_copy(request,root,output,capacity,required,requirements,io,strides);
    filtered.count=count;
    const HRESULT status=compile_bound_root_copy(request,&filtered,output,capacity,required,requirements,io,strides);
    if(status==S_OK || status==QLDX12_MORE_DATA) {
        UINT used[64],inputs[64];UINT16 declared[64]={0};
        CopyMemory(used,requirements->resource_bytes,sizeof(used));
        CopyMemory(inputs,io->resource_bytes,sizeof(inputs));
        if(strides)CopyMemory(declared,strides,sizeof(declared));
        ZeroMemory(requirements->resource_bytes,sizeof(used));
        ZeroMemory(io->resource_bytes,sizeof(inputs));
        if(strides)ZeroMemory(strides,sizeof(declared));
        for(UINT i=0;i<count;++i) {
            requirements->resource_bytes[original[i]]=used[i];
            io->resource_bytes[original[i]]=inputs[i];
            if(strides)strides[original[i]]=declared[i];
        }
    }
    return status;
}
static HRESULT compile_root_copy(const QL_SHADER_NATIVE_REQUEST *request,const QLDX12_ROOT_PLAN *root,
    void *output,SIZE_T capacity,SIZE_T *required,QL_SHADER_NATIVE_BINDING_REQUIREMENTS *requirements,
    QL_SHADER_NATIVE_IO_REQUIREMENTS *io,UINT16 *strides,UINT16 *formats,UINT64 sampled[6],QL_SHADER_NATIVE_SRV_LAYOUTS *layouts,QL_SHADER_NATIVE_SAMPLER_MODES *modes)
{
    BOOL arrays=FALSE;for(UINT i=0;i<root->count;++i)if(root->range_counts[i])arrays=TRUE;
    HRESULT status=arrays?E_NOINTERFACE:compile_unsampled_root_copy(request,root,output,capacity,required,requirements,io,strides);
    if(status==E_NOINTERFACE && request->stage==QL_SHADER_STAGE_COMPUTE) {
        QL_SHADER_NATIVE_BINDING_PLAN bindings={0};bindings.count=root->count;bindings.words=root->words;bindings.descriptors=root->descriptors;
        for(UINT i=0;i<root->count;++i){const QLDX12_ROOT_PARAMETER *p=&root->parameters[i];bindings.bindings[i]=compiler_root_binding(root,i);
            if(p->kind==2)bindings.bindings[i]=(QL_SHADER_NATIVE_RESOURCE_BINDING){QL_SHADER_NATIVE_BINDING_ROOT_UNIFORM,p->register_index,p->space,p->offset,0,i};
            if(p->kind==3 || p->kind==6)bindings.bindings[i]=(QL_SHADER_NATIVE_RESOURCE_BINDING){QL_SHADER_NATIVE_BINDING_DESCRIPTOR_SRV,p->register_index,p->space,p->offset,0,i};
            if(p->kind==8 || p->kind==11)bindings.bindings[i]=(QL_SHADER_NATIVE_RESOURCE_BINDING){QL_SHADER_NATIVE_BINDING_SAMPLER,p->register_index,p->space,0,p->visibility,i};
            if(p->kind==4 || p->kind==7)bindings.bindings[i]=(QL_SHADER_NATIVE_RESOURCE_BINDING){QL_SHADER_NATIVE_BINDING_DESCRIPTOR_UAV,p->register_index,p->space,p->offset,0,i};
        }
        status=ql_dx12_shader_native_sampled_usage_copy(request,&bindings,io,strides,formats,sampled,layouts,modes,output,capacity,required);
        if(status==S_OK || status==QLDX12_MORE_DATA){CopyMemory(requirements->resource_bytes,io->resource_bytes,sizeof(io->resource_bytes));ZeroMemory(io,sizeof(*io));}
        return status;
    }
    if(status!=E_NOINTERFACE || (request->stage!=QL_SHADER_STAGE_VERTEX && request->stage!=QL_SHADER_STAGE_PIXEL && request->stage!=QL_SHADER_STAGE_GEOMETRY && request->stage!=QL_SHADER_STAGE_HULL && request->stage!=QL_SHADER_STAGE_DOMAIN))return status;
    // Try bounded root uniforms with ordinary buffer SRVs first, then image SRVs.
    // The original static physical-address compilation above remains the fast path.
    for(UINT images=0;images<3;++images){
        QL_SHADER_NATIVE_BINDING_PLAN bindings={0};bindings.count=root->count;bindings.words=root->words;bindings.descriptors=root->descriptors;
        BOOL changed=images!=0;
        for(UINT i=0;i<root->count;++i){
            const QLDX12_ROOT_PARAMETER *p=&root->parameters[i];
            bindings.bindings[i]=compiler_root_binding(root,i);
            if(p->kind==2){bindings.bindings[i]=(QL_SHADER_NATIVE_RESOURCE_BINDING){QL_SHADER_NATIVE_BINDING_ROOT_UNIFORM,p->register_index,p->space,p->offset,p->visibility,i};changed=TRUE;}
            if(images==1 && p->kind==6)bindings.bindings[i]=(QL_SHADER_NATIVE_RESOURCE_BINDING){QL_SHADER_NATIVE_BINDING_SAMPLED_IMAGE,p->register_index,p->space,p->offset,p->visibility,i};
            if(images==2 && (p->kind==4 || p->kind==7))bindings.bindings[i]=(QL_SHADER_NATIVE_RESOURCE_BINDING){QL_SHADER_NATIVE_BINDING_DESCRIPTOR_UAV,p->register_index,p->space,p->offset,p->visibility,i};
            if(images==2 && (p->kind==3 || p->kind==6))bindings.bindings[i]=(QL_SHADER_NATIVE_RESOURCE_BINDING){QL_SHADER_NATIVE_BINDING_DESCRIPTOR_SRV,p->register_index,p->space,p->offset,p->visibility,i};
            if(p->kind==8 || p->kind==11)bindings.bindings[i]=(QL_SHADER_NATIVE_RESOURCE_BINDING){QL_SHADER_NATIVE_BINDING_SAMPLER,p->register_index,p->space,0,p->visibility,i};
        }
        if(!changed)continue;
        status=ql_dx12_shader_native_sampled_usage_copy(request,&bindings,io,strides,formats,sampled,layouts,modes,output,capacity,required);
        if(status!=E_NOINTERFACE)break;
    }
    if(status==S_OK || status==QLDX12_MORE_DATA)CopyMemory(requirements->resource_bytes,io->resource_bytes,sizeof(io->resource_bytes));
    return status;
}
HRESULT ql_dx12_vk_shader_set_resource_bindings(uintptr_t,const UINT64 [4]);
HRESULT ql_dx12_vk_shader_set_rasterizer_discard(uintptr_t,BOOL);
HRESULT ql_dx12_vk_shader_set_compute_bindings(uintptr_t,const UINT64 [2]);
static HRESULT compile_stream_output_root(const QL_SHADER_NATIVE_REQUEST *request,const QLDX12_ROOT_PLAN *root,const QL_SHADER_NATIVE_SO_PLAN *so,const QL_SHADER_NATIVE_LOGICAL_BINDING *logical,UINT logical_count,void *output,SIZE_T capacity,SIZE_T *required,QL_SHADER_NATIVE_BINDING_REQUIREMENTS *requirements,QL_SHADER_NATIVE_IO_REQUIREMENTS *io,UINT16 *strides,UINT16 *formats,UINT64 sampled[6],QL_SHADER_NATIVE_SRV_LAYOUTS *layouts,QL_SHADER_NATIVE_SAMPLER_MODES *modes)
{
 if(!so && !logical_count)return compile_root_copy(request,root,output,capacity,required,requirements,io,strides,formats,sampled,layouts,modes);
 QL_SHADER_NATIVE_BINDING_PLAN bindings={0};bindings.count=root->count;bindings.words=root->words;bindings.descriptors=root->descriptors;
 for(UINT i=0;i<root->count;++i){const QLDX12_ROOT_PARAMETER *p=&root->parameters[i];bindings.bindings[i]=compiler_root_binding(root,i);
  if(p->kind==2)bindings.bindings[i]=(QL_SHADER_NATIVE_RESOURCE_BINDING){QL_SHADER_NATIVE_BINDING_ROOT_UNIFORM,p->register_index,p->space,p->offset,p->visibility,i};
  if(p->kind==3 || p->kind==6)bindings.bindings[i]=(QL_SHADER_NATIVE_RESOURCE_BINDING){QL_SHADER_NATIVE_BINDING_DESCRIPTOR_SRV,p->register_index,p->space,p->offset,p->visibility,i};
  if(p->kind==4 || p->kind==7)bindings.bindings[i]=(QL_SHADER_NATIVE_RESOURCE_BINDING){QL_SHADER_NATIVE_BINDING_DESCRIPTOR_UAV,p->register_index,p->space,p->offset,p->visibility,i};
  if(p->kind==8 || p->kind==11)bindings.bindings[i]=(QL_SHADER_NATIVE_RESOURCE_BINDING){QL_SHADER_NATIVE_BINDING_SAMPLER,p->register_index,p->space,0,p->visibility,i};
 }
 HRESULT status=logical_count?ql_dx12_shader_native_mapped_usage_copy(request,&bindings,logical,logical_count,so,io,strides,formats,sampled,layouts,modes,output,capacity,required):ql_dx12_shader_native_stream_output_usage_copy(request,&bindings,so,io,strides,formats,sampled,layouts,modes,output,capacity,required);
 if(status==S_OK || status==QLDX12_MORE_DATA){CopyMemory(requirements->resource_bytes,io->resource_bytes,sizeof(io->resource_bytes));if(request->stage==QL_SHADER_STAGE_COMPUTE)ZeroMemory(io,sizeof(*io));}return status;
}
HRESULT ql_dx12_native_compile_module(uintptr_t adapter, uintptr_t request_pointer,const QLDX12_ROOT_PLAN *root,const QL_SHADER_NATIVE_LOGICAL_BINDING *logical,UINT logical_count,
    uintptr_t *owner,UINT resource_bytes[64],UINT16 buffer_strides[64],QL_SHADER_NATIVE_IO_REQUIREMENTS *io,UINT64 sampled[6],UINT16 buffer_formats[64],const QL_SHADER_NATIVE_SO_PLAN *so,QL_SHADER_NATIVE_SRV_LAYOUTS *layouts,QL_SHADER_NATIVE_SAMPLER_MODES *modes)
{
    QL_SHADER_NATIVE_BINDING_REQUIREMENTS first={0},second={0};
    QL_SHADER_NATIVE_IO_REQUIREMENTS first_io={0},second_io={0};
    const QL_SHADER_NATIVE_REQUEST *request = (const void *)request_pointer;
    QL_SHADER_NATIVE_SRV_LAYOUTS first_layouts={.version=QL_SHADER_NATIVE_SRV_LAYOUT_VERSION,.bytes=sizeof(first_layouts)},second_layouts={.version=QL_SHADER_NATIVE_SRV_LAYOUT_VERSION,.bytes=sizeof(second_layouts)};
    QL_SHADER_NATIVE_SAMPLER_MODES first_modes={0},second_modes={0};
    UINT64 first_sampled[6]={0},second_sampled[6]={0};UINT16 first_formats[64]={0},second_formats[64]={0};
    SIZE_T required = 0, copied = 0;
    void *words;
    HRESULT status = compile_stream_output_root(request,root,so,logical,logical_count, NULL, 0, &required,&first,&first_io,NULL,first_formats,first_sampled,&first_layouts,&first_modes);

    if (status != QLDX12_MORE_DATA) {
        return FAILED(status) ? status : E_FAIL;
    }

    if (!required || required > QL_SHADER_MAX_OUTPUT || required % sizeof(uint32_t)) {
        return E_FAIL;
    }

    words = HeapAlloc(GetProcessHeap(), 0, required);

    if (!words) {
        return E_OUTOFMEMORY;
    }

    status = compile_stream_output_root(request,root,so,logical,logical_count, words, required, &copied,&second,&second_io,buffer_strides,second_formats,second_sampled,&second_layouts,&second_modes);

    if (SUCCEEDED(status) && (copied != required || memcmp(&first,&second,sizeof(first)) || memcmp(&first_io,&second_io,sizeof(first_io)) || memcmp(first_sampled,second_sampled,sizeof(first_sampled)) || memcmp(first_formats,second_formats,sizeof(first_formats)) || memcmp(&first_layouts,&second_layouts,sizeof(first_layouts)) || memcmp(&first_modes,&second_modes,sizeof(first_modes)))) {
        status = E_FAIL;
    }

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_shader_module_create(adapter, words, copied, owner);
        if(SUCCEEDED(status)){
            status=ql_dx12_vk_shader_set_resource_bindings(*owner,second_sampled);
            if(SUCCEEDED(status)){
                QLDX12_DESCRIPTOR_WINDOW windows[256]={{0}};
                for(UINT i=0;i<second_layouts.count && i<QL_SHADER_NATIVE_SRV_LAYOUT_LIMIT;++i){const QL_SHADER_NATIVE_SRV_LAYOUT *r=&second_layouts.ranges[i];if((r->binding>=128 && r->binding<192) || !r->count){status=E_NOINTERFACE;break;}if(r->first+r->count>128){status=E_NOINTERFACE;break;}ql_dx12_window_add(&windows[r->binding],r->first,r->count);}
                if(SUCCEEDED(status))status=ql_dx12_vk_shader_set_descriptor_windows(*owner,windows);
            }
            if(SUCCEEDED(status) && so)status=ql_dx12_vk_shader_set_rasterizer_discard(*owner,so->rasterized_stream==UINT_MAX);
            if(SUCCEEDED(status))status=ql_dx12_vk_shader_set_compute_bindings(*owner,&second_sampled[4]);
            if(SUCCEEDED(status)){memcpy(resource_bytes,second.resource_bytes,sizeof(second.resource_bytes));*io=second_io;CopyMemory(sampled,second_sampled,sizeof(second_sampled));CopyMemory(buffer_formats,second_formats,sizeof(second_formats));*layouts=second_layouts;*modes=second_modes;}
        }
    }

    HeapFree(GetProcessHeap(), 0, words);
    return status;
}

static HRESULT APIENTRY shader_info(D3D12DDI_HDEVICE device, D3D12DDI_HSHADER shader,
    UINT bytes, QLDX12_NATIVE_SHADER_INFO *output)
{
    QLDX12_NATIVE_SHADER_INFO info;
    uint64_t device_cookie, shader_cookie;
    HRESULT status;

    if (bytes != sizeof(info) ||
        !ql_dx12_native_output_available((uintptr_t)output, sizeof(info))) {
        return E_INVALIDARG;
    }

    status = ql_dx12_native_cookie_for(device.pDrvPrivate,
        QLDX12_NATIVE_KIND_DEVICE, &device_cookie);

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_cookie_for(shader.pDrvPrivate,
            QLDX12_NATIVE_KIND_SHADER, &shader_cookie);
    }

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_shader_info((uintptr_t)device.pDrvPrivate, device_cookie,
            (uintptr_t)shader.pDrvPrivate, shader_cookie, &info);
    }

    if (SUCCEEDED(status)) {
        memcpy(output, &info, sizeof(info));
    }

    return status;
}

HRESULT ql_dx12_native_shader_functions(UINT version, UINT bytes,
    QLDX12_NATIVE_SHADER_FUNCTIONS *output)
{
    QLDX12_NATIVE_SHADER_FUNCTIONS functions;

    if (!output || version != QLDX12_NS_BUNDLE_VERSION || bytes != sizeof(functions) ||
        !ql_dx12_native_output_available((uintptr_t)output, sizeof(functions))) {
        return E_INVALIDARG;
    }

    memset(&functions, 0, sizeof(functions));
    functions.version = QLDX12_NS_BUNDLE_VERSION;
    functions.bytes = sizeof(functions);
    functions.CalcPrivateRootSignatureSize = root_size;
    functions.CreateRootSignature = root_create;
    functions.DestroyRootSignature = root_destroy;
    functions.CalcPrivateShaderSize = shader_size;
    functions.CreateVertexShader = vertex_create;
    functions.CreateComputeShader = compute_create;
    functions.DestroyShader = shader_destroy;
    functions.RetireRootSignature = root_retire;
    functions.RetireShader = shader_retire;
    functions.QueryShaderInfo = shader_info;
    memcpy(output, &functions, sizeof(functions));
    return S_OK;
}

HRESULT ql_dx12_native_pixel_shader_functions(UINT version, UINT bytes,
    QLDX12_NATIVE_PIXEL_SHADER_FUNCTIONS *output)
{
    QLDX12_NATIVE_PIXEL_SHADER_FUNCTIONS functions;

    if (version != QLDX12_NS_PIXEL_BUNDLE_VERSION || bytes != sizeof(functions) ||
        !ql_dx12_native_output_available((uintptr_t)output, sizeof(functions))) {
        return E_INVALIDARG;
    }

    memset(&functions, 0, sizeof(functions));
    functions.version = QLDX12_NS_PIXEL_BUNDLE_VERSION;
    functions.bytes = sizeof(functions);
    functions.CalcPrivateShaderSize = pixel_size;
    functions.CreatePixelShader = pixel_create;
    functions.DestroyShader = shader_destroy;
    functions.RetireShader = shader_retire;
    functions.QueryShaderInfo = shader_info;
    memcpy(output, &functions, sizeof(functions));
    return S_OK;
}

_Static_assert(QL_SHADER_NATIVE_SYSTEM_LAYER == D3D10_SB_NAME_RENDER_TARGET_ARRAY_INDEX,
    "genuine R0 layer system value");
int32_t ql_dx12_native_device_layer_output(uintptr_t device, uint64_t cookie);

/* Separate optional query: preserve the original native shader bundle ABI. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalGetNativeLayerSupport(
    D3D12DDI_HDEVICE device, UINT *output)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    uint64_t cookie;
    HRESULT status;

    if (!ql_dx12_native_u32_output_available((uintptr_t)output)) {
        return E_INVALIDARG;
    }
    status = ql_dx12_native_cookie_for(device.pDrvPrivate, QLDX12_NATIVE_KIND_DEVICE, &cookie);
    if (FAILED(status)) {
        return status;
    }
    status = ql_dx12_native_callback_begin((uintptr_t)device.pDrvPrivate, cookie, &lease);
    if (FAILED(status)) {
        return status;
    }
    status = ql_dx12_native_device_layer_output((uintptr_t)device.pDrvPrivate, cookie);
    if (SUCCEEDED(status)) {
        const BOOL compiler = (ql_dx12_shader_native_features() & QL_SHADER_NATIVE_FEATURE_VERTEX_LAYER) != 0;
        *output = status && compiler ? 1 : 0;
        status = S_OK;
    }
    ql_dx12_native_callback_end(&lease);
    return status;
}

__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalSaveNativeRoot(D3D12DDI_HDEVICE device,D3D12DDI_HROOTSIGNATURE root,UINT *buffer,SIZE_T *bytes){
    if(!bytes||(uintptr_t)bytes%sizeof(SIZE_T)||!ql_dx12_native_u32_range_available((uintptr_t)bytes,sizeof(*bytes)))return E_INVALIDARG;
    if(buffer&&*bytes&&(!ql_dx12_native_u32_range_available((uintptr_t)buffer,*bytes)||!ql_dx12_native_storage_disjoint(buffer,*bytes,bytes,sizeof(*bytes))))return E_INVALIDARG;
    uint64_t device_cookie,root_cookie;HRESULT status=ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&device_cookie);
    if(SUCCEEDED(status))status=ql_dx12_native_cookie_for(root.pDrvPrivate,QLDX12_NATIVE_KIND_ROOT_SIGNATURE,&root_cookie);
    return SUCCEEDED(status)?ql_dx12_native_root_cache_write((uintptr_t)device.pDrvPrivate,device_cookie,(uintptr_t)root.pDrvPrivate,root_cookie,buffer,bytes):status;
}
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalRestoreNativeRoot(D3D12DDI_HDEVICE device,D3D12DDI_HROOTSIGNATURE root,const UINT *buffer,SIZE_T bytes){
    if(!buffer||!ql_dx12_native_storage_disjoint(root.pDrvPrivate,QLDX12_NATIVE_STORAGE_BYTES,buffer,bytes))return E_INVALIDARG;
    uint64_t device_cookie,cookie;HRESULT status=ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&device_cookie);
    if(SUCCEEDED(status))status=ql_dx12_native_root_cache_restore((uintptr_t)device.pDrvPrivate,device_cookie,(uintptr_t)root.pDrvPrivate,buffer,bytes,&cookie);
    if(SUCCEEDED(status))ql_dx12_native_write_cookie(root.pDrvPrivate,cookie);return status;
}

HRESULT ql_dx12_native_restore_module(uintptr_t adapter,const void *data,SIZE_T bytes,uintptr_t *owner){return ql_dx12_shader_cache_restore_using(ql_dx12_native_shader_module_create,adapter,data,bytes,owner);}
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalSaveNativeShader(D3D12DDI_HDEVICE device,D3D12DDI_HSHADER shader,UINT *buffer,SIZE_T *bytes){
    if(!bytes||(uintptr_t)bytes%sizeof(SIZE_T)||!ql_dx12_native_u32_range_available((uintptr_t)bytes,sizeof(*bytes)))return E_INVALIDARG;
    if(buffer&&*bytes&&(!ql_dx12_native_u32_range_available((uintptr_t)buffer,*bytes)||!ql_dx12_native_storage_disjoint(buffer,*bytes,bytes,sizeof(*bytes))))return E_INVALIDARG;
    uint64_t dc,sc;HRESULT status=ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&dc);
    if(SUCCEEDED(status))status=ql_dx12_native_cookie_for(shader.pDrvPrivate,QLDX12_NATIVE_KIND_SHADER,&sc);
    return SUCCEEDED(status)?ql_dx12_native_shader_cache_write((uintptr_t)device.pDrvPrivate,dc,(uintptr_t)shader.pDrvPrivate,sc,buffer,bytes):status;
}
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalRestoreNativeShader(D3D12DDI_HDEVICE device,D3D12DDI_HROOTSIGNATURE root,D3D12DDI_HSHADER shader,const UINT *buffer,SIZE_T bytes){
    if(!buffer||!ql_dx12_native_storage_disjoint(shader.pDrvPrivate,QLDX12_NATIVE_STORAGE_BYTES,buffer,bytes))return E_INVALIDARG;
    uint64_t dc,rc,cookie;HRESULT status=ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&dc);
    if(SUCCEEDED(status))status=ql_dx12_native_cookie_for(root.pDrvPrivate,QLDX12_NATIVE_KIND_ROOT_SIGNATURE,&rc);
    if(SUCCEEDED(status))status=ql_dx12_native_shader_cache_restore((uintptr_t)device.pDrvPrivate,dc,(uintptr_t)root.pDrvPrivate,rc,(uintptr_t)shader.pDrvPrivate,buffer,bytes,&cookie);
    if(SUCCEEDED(status))ql_dx12_native_write_cookie(shader.pDrvPrivate,cookie);return status;
}
