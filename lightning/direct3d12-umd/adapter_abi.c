/*
 * Module: lightning.direct3d12_umd.adapter_abi
 * Purpose: Export the official Windows D3D12 adapter and native shader negotiation.
 * Created: 2026-10-24
 * Architecture: WDK types stay in this thin shim; Rust owns opaque adapter
 * lifetimes and lazy capability policy. The public entry negotiates the native
 * R0 tables; renderer capability queries still determine feature-level support.
 */
#include "native_objects.h"
#include "native_dispatch.h"
#include "native_fences.h"
#include "native_resources.h"
#include "native_images.h"
#include "native_descriptors.h"
#include "native_shaders.h"
#include "native_pixel_shaders.h"
#include "native_commands.h"
#include "native_compute_commands.h"
#include "native_direct_commands.h"
#include "native_draw_commands.h"
#include "native_render_target_commands.h"
#include "native_image_transition_commands.h"
#include "native_image_readback_commands.h"
#include "native_image_upload_commands.h"
#include "native_command_reset.h"
#include "native_pipelines.h"
#include "native_fixed_states.h"
#include "native_graphics_pipelines.h"
#include <d3d12umddi.h>
#include "shader_contract.h"
#include "native_capability_status.h"
#include "shader_native_loader.h"

/* Opt-in probe diagnostics. The caller can capture stderr without attaching
 * a debugger to Windows or changing the graphics configuration. */
static void trace_negotiation(const char *name, UINT value)
{
    char enabled[2], line[96];
    if (GetEnvironmentVariableA("QEMU_LIGHTNING_D3D12_TRACE", enabled, sizeof(enabled)) != 1 ||
        enabled[0] != '1') return;
    DWORD written;
    int length = wsprintfA(line, "Lightning D3D12 %s 0x%08x\r\n", name, value);
    WriteFile(GetStdHandle(STD_ERROR_HANDLE), line, (DWORD)length, &written, NULL);
}

static BOOL adapter_live(D3D12DDI_HADAPTER adapter)
{
    return ql_dx12_adapter_live((uintptr_t)adapter.pDrvPrivate) != 0;
}

static SIZE_T APIENTRY private_device_size(D3D12DDI_HADAPTER adapter,
    const D3D12DDIARG_CALCPRIVATEDEVICESIZE *args)
{
    trace_negotiation("CalcPrivateDeviceSize", args ? args->Version : 0);
    if (!ql_dx12_adapter_native_r0_version((uintptr_t)adapter.pDrvPrivate)) {
        return 0;
    }
    return ql_dx12_native_ddi_private_device_size(adapter, args);
}

static HRESULT APIENTRY create_device(D3D12DDI_HADAPTER adapter,
    const D3D12DDIARG_CREATEDEVICE_0003 *args)
{
    trace_negotiation("CreateDevice", args ? args->Version : 0);
    if (!adapter_live(adapter) || args == NULL) {
        return E_INVALIDARG;
    }

    if (!ql_dx12_adapter_native_r0_version((uintptr_t)adapter.pDrvPrivate)) {
        return E_NOINTERFACE;
    }
    return ql_dx12_native_ddi_create_device(adapter, args);
}

static HRESULT APIENTRY close_adapter(D3D12DDI_HADAPTER adapter)
{
    return ql_dx12_adapter_close((uintptr_t)adapter.pDrvPrivate);
}

/* Thin compile-time WDK version list; all negotiation, sizing, and validation
 * are owned by Rust (ql_dx12_native_supported_versions / native_objects). */
const UINT64 *ql_dx12_wdk_supported_versions(UINT32 *count)
{
    static const UINT64 versions[] = {
        D3D12DDI_SUPPORTED_0003,
#ifdef D3D12DDI_SUPPORTED_0010
        D3D12DDI_SUPPORTED_0010,
#endif
#ifdef D3D12DDI_SUPPORTED_0020
        D3D12DDI_SUPPORTED_0020,
#endif
#ifdef D3D12DDI_SUPPORTED_0030
        D3D12DDI_SUPPORTED_0030,
#endif
#ifdef D3D12DDI_SUPPORTED_0050
        D3D12DDI_SUPPORTED_0050,
#endif
#ifdef D3D12DDI_SUPPORTED_0073
        D3D12DDI_SUPPORTED_0073,
#endif
#ifdef D3D12DDI_SUPPORTED_0080
        D3D12DDI_SUPPORTED_0080,
#endif
#ifdef D3D12DDI_SUPPORTED_0086
        D3D12DDI_SUPPORTED_0086,
#endif
#ifdef D3D12DDI_SUPPORTED_0089
        D3D12DDI_SUPPORTED_0089,
#endif
#ifdef D3D12DDI_SUPPORTED_0095
        D3D12DDI_SUPPORTED_0095,
#endif
#ifdef D3D12DDI_SUPPORTED_0101
        D3D12DDI_SUPPORTED_0101,
#endif
    };
    if (count) {
        *count = (UINT32)(sizeof(versions) / sizeof(versions[0]));
    }
    return versions;
}

static HRESULT APIENTRY supported_versions(D3D12DDI_HADAPTER adapter,
    UINT32 *entries, UINT64 *versions)
{
    UINT32 available_count = 0;
    const UINT64 *available = ql_dx12_wdk_supported_versions(&available_count);
    trace_negotiation("GetSupportedVersions", versions != NULL);
    return ql_dx12_native_supported_versions((uintptr_t)adapter.pDrvPrivate,
        available, available_count, entries, versions);
}

/* The shader-model descriptor contains caller pointers. Snapshot it before
 * publishing a count, reject overflow and output aliases, and never touch model
 * array bytes beyond the returned count. Native R0 adapters advertise SM 5.1. */
static BOOL disjoint_storage(const void *first, SIZE_T first_bytes,
    const void *second, SIZE_T second_bytes)
{
    uintptr_t first_start = (uintptr_t)first;
    uintptr_t second_start = (uintptr_t)second;

    if (first_bytes > UINTPTR_MAX - first_start ||
        second_bytes > UINTPTR_MAX - second_start) {
        return FALSE;
    }

    return first_bytes == 0 || second_bytes == 0 ||
        first_start + first_bytes <= second_start ||
        second_start + second_bytes <= first_start;
}

UINT ql_dx12_native_runtime_implementation_blockers(void);
static HRESULT minimum_runtime_caps(D3D12DDI_HADAPTER adapter,QLDX12_NATIVE_CAPABILITY_STATUS *caps)
{
    if (ql_dx12_adapter_native_r0_version((uintptr_t)adapter.pDrvPrivate) < QLDX12_NATIVE_R0_MAPPED_RESOURCE_PROFILE) {
        return E_NOINTERFACE;
    }
    const UINT missing=ql_dx12_native_runtime_implementation_blockers();
    trace_negotiation("NativeImplementationBlockers",missing);
    if(missing)return E_NOINTERFACE;
    HRESULT status=ql_dx12_native_capability_status((uintptr_t)adapter.pDrvPrivate,sizeof(*caps),caps);
    if(FAILED(status))return status;
    trace_negotiation("NativeCapsBlockers",caps->blockers);
    return caps->public_runtime_ready?S_OK:E_NOINTERFACE;
}

static HRESULT APIENTRY get_caps(D3D12DDI_HADAPTER adapter,
    const D3D12DDIARG_GETCAPS *args)
{
    trace_negotiation("GetCaps", args ? args->Type : 0);
    D3D12DDIARG_GETCAPS query;
    UINT features, models;
    HRESULT status;

    if (args == NULL) {
        return E_INVALIDARG;
    }

    query = *args;

    if (!adapter_live(adapter) || (query.DataSize != 0 && query.pData == NULL)) {
        return E_INVALIDARG;
    }

    /* Official R0 answers use the selected native implementation report. */
    switch (query.Type) {
    case D3D12DDICAPS_TYPE_3DPIPELINESUPPORT: {
        if (query.pInfo || query.DataSize != sizeof(D3D12DDI_3DPIPELINELEVEL) ||
            !disjoint_storage(args,sizeof(*args),query.pData,query.DataSize)) return E_INVALIDARG;
        QLDX12_NATIVE_CAPABILITY_STATUS caps;
        status=minimum_runtime_caps(adapter,&caps);if(FAILED(status))return status;
        *(D3D12DDI_3DPIPELINELEVEL *)query.pData=D3D12DDI_3DPIPELINELEVEL_11_0;
        return S_OK;
    }
    case D3D12DDICAPS_TYPE_D3D12_OPTIONS: {
        if (query.pInfo || !disjoint_storage(args, sizeof(*args), query.pData, query.DataSize)) {
            return E_INVALIDARG;
        }
        BOOL recognized_size = query.DataSize == sizeof(D3D12DDI_D3D12_OPTIONS_DATA_0003);
#ifdef D3D12DDI_SUPPORTED_0033
        recognized_size = recognized_size || query.DataSize == sizeof(D3D12DDI_D3D12_OPTIONS_DATA_0033);
#endif
#ifdef D3D12DDI_SUPPORTED_0054
        recognized_size = recognized_size || query.DataSize == sizeof(D3D12DDI_D3D12_OPTIONS_DATA_0054);
#endif
#ifdef D3D12DDI_SUPPORTED_0073
        recognized_size = recognized_size || query.DataSize == sizeof(D3D12DDI_D3D12_OPTIONS_DATA_0073);
#endif
#ifdef D3D12DDI_SUPPORTED_0080
        recognized_size = recognized_size || query.DataSize == sizeof(D3D12DDI_D3D12_OPTIONS_DATA_0080);
#endif
#ifdef D3D12DDI_SUPPORTED_0086
        recognized_size = recognized_size || query.DataSize == sizeof(D3D12DDI_D3D12_OPTIONS_DATA_0086);
#endif
#ifdef D3D12DDI_SUPPORTED_0089
        recognized_size = recognized_size || query.DataSize == sizeof(D3D12DDI_D3D12_OPTIONS_DATA_0089);
#endif
        if (!recognized_size) {
            return E_INVALIDARG;
        }
        QLDX12_NATIVE_D3D12_OPTIONS opts = {0};
        status = ql_dx12_native_d3d12_options((uintptr_t)adapter.pDrvPrivate, sizeof(opts), &opts);
        if (FAILED(status)) {
            return status;
        }
        /* All extended D3D12_OPTIONS_DATA_00xx structs share the 0003 prefix.
         * Advanced tiers (RenderPassTier, RaytracingTier, VariableShadingRateTier,
         * MeshShaderTier, EnhancedBarriersSupported) are populated strictly from
         * Rust-verified physical Vulkan 1.3 / extension evidence. */
        ZeroMemory(query.pData, query.DataSize);
        D3D12DDI_D3D12_OPTIONS_DATA_0003 *base = (D3D12DDI_D3D12_OPTIONS_DATA_0003 *)query.pData;
        base->ResourceBindingTier = (D3D12DDI_RESOURCE_BINDING_TIER)opts.resource_binding_tier;
        base->ResourceHeapTier = (D3D12DDI_RESOURCE_HEAP_TIER)opts.resource_heap_tier;
#ifdef D3D12DDI_SUPPORTED_0054
        if (query.DataSize >= sizeof(D3D12DDI_D3D12_OPTIONS_DATA_0054)) {
            D3D12DDI_D3D12_OPTIONS_DATA_0054 *o54 = (D3D12DDI_D3D12_OPTIONS_DATA_0054 *)query.pData;
            o54->RenderPassTier = (D3D12DDI_RENDER_PASS_TIER)opts.render_passes_tier;
            o54->RaytracingTier = (D3D12DDI_RAYTRACING_TIER)opts.raytracing_tier;
        }
#endif
#ifdef D3D12DDI_SUPPORTED_0073
        if (query.DataSize >= sizeof(D3D12DDI_D3D12_OPTIONS_DATA_0073)) {
            D3D12DDI_D3D12_OPTIONS_DATA_0073 *o73 = (D3D12DDI_D3D12_OPTIONS_DATA_0073 *)query.pData;
            o73->VariableShadingRateTier = (D3D12DDI_VARIABLE_SHADING_RATE_TIER)opts.variable_shading_rate_tier;
            o73->MeshShaderTier = (D3D12DDI_MESH_SHADER_TIER)opts.mesh_shader_tier;
        }
#endif
#ifdef D3D12DDI_SUPPORTED_0089
        if (query.DataSize >= sizeof(D3D12DDI_D3D12_OPTIONS_DATA_0089)) {
            D3D12DDI_D3D12_OPTIONS_DATA_0089 *o89 = (D3D12DDI_D3D12_OPTIONS_DATA_0089 *)query.pData;
            o89->EnhancedBarriersSupported = opts.enhanced_barriers_supported != 0;
        }
#endif
        return S_OK;
    }
    case D3D12DDICAPS_TYPE_GPUVA_CAPS:
        if (!query.pInfo || query.DataSize != sizeof(D3D12DDI_GPUVA_CAPS_0004) || *(const UINT *)query.pInfo != 0 ||
            !disjoint_storage(query.pInfo, sizeof(UINT), query.pData, query.DataSize) ||
            !disjoint_storage(args, sizeof(*args), query.pData, query.DataSize)) return E_INVALIDARG;
        if (ql_dx12_adapter_native_r0_version((uintptr_t)adapter.pDrvPrivate) < QLDX12_NATIVE_R0_MAPPED_RESOURCE_PROFILE)
            return E_NOINTERFACE;
        return ql_dx12_native_gpuva_bits((uintptr_t)adapter.pDrvPrivate,
            &((D3D12DDI_GPUVA_CAPS_0004 *)query.pData)->MaxGPUVirtualAddressBitsPerResource);
    case D3D12DDICAPS_TYPE_TEXTURE_LAYOUT:
    case D3D12DDICAPS_TYPE_TEXTURE_LAYOUT1: {
        const BOOL extended = query.Type == D3D12DDICAPS_TYPE_TEXTURE_LAYOUT1;
        if (ql_dx12_adapter_native_r0_version((uintptr_t)adapter.pDrvPrivate) < QLDX12_NATIVE_R0_MAPPED_RESOURCE_PROFILE)
            return E_NOINTERFACE;
        if (!disjoint_storage(args, sizeof(*args), query.pData, query.DataSize)) return E_INVALIDARG;
        if (!query.pInfo) {
            const D3D12DDI_TEXTURE_LAYOUT_CAPS_0001 caps = {1, 0, FALSE, FALSE};
            if (query.DataSize != sizeof(caps) &&
                (extended || query.DataSize != sizeof(D3D12DDI_TEXTURE_LAYOUT_CAPS))) return E_INVALIDARG;
            CopyMemory(query.pData, &caps, query.DataSize);
        } else {
            const UINT count = extended ? 6 : 2;
            if (query.DataSize != count * sizeof(D3D12DDI_SWIZZLE_PATTERN) || *(const UINT *)query.pInfo != 0 ||
                !disjoint_storage(query.pInfo, sizeof(UINT), query.pData, query.DataSize)) return E_INVALIDARG;
            D3D12DDI_SWIZZLE_PATTERN *patterns = query.pData;
            for (UINT i = 0; i < count; ++i) patterns[i] = D3D12DDI_SP_ROW_MAJOR;
        }
        return S_OK;
    }
    case D3D12DDICAPS_TYPE_SWIZZLE_PATTERN:
        if (!query.pInfo || (query.DataSize != sizeof(D3D12DDI_SWIZZLE_PATTERN_DESC_0003) &&
            query.DataSize != sizeof(D3D12DDI_SWIZZLE_PATTERN_DESC_0004))) return E_INVALIDARG;
        return E_NOINTERFACE;
    case D3D12DDICAPS_TYPE_TEXTURE_LAYOUT_SETS: {
        const UINT *selection = query.pInfo;
        const D3D12DDI_ROW_MAJOR_LAYOUT_SUB_CAPS footprint = {
            .MaxElementSize = 16, .BaseOffsetAlignment = 512,
            .PitchAlignment = 256, .DepthPitchAlignment = 256,
        };
        const D3D12DDI_ROW_MAJOR_LAYOUT_CAPS layout = {
            .SubCaps = {footprint, footprint}, .Flags = D3D12DDI_ROW_MAJOR_LAYOUT_FLAG_NONE,
        };
        if (!selection || query.DataSize != sizeof(layout) ||
            !disjoint_storage(args, sizeof(*args), query.pData, sizeof(layout)) ||
            !disjoint_storage(selection, 2 * sizeof(UINT), query.pData, sizeof(layout)) ||
            selection[0] != D3D12DDI_TL_ROW_MAJOR || selection[1] > D3D12DDI_FUNCUNIT_COPY_DST)
            return E_INVALIDARG;
        if (ql_dx12_adapter_native_r0_version((uintptr_t)adapter.pDrvPrivate) < QLDX12_NATIVE_R0_MAPPED_RESOURCE_PROFILE)
            return E_NOINTERFACE;
        *(D3D12DDI_ROW_MAJOR_LAYOUT_CAPS *)query.pData = layout;
        return S_OK;
    }

    case D3D12DDICAPS_TYPE_MEMORY_ARCHITECTURE: {
        const D3D12DDI_MEMORY_ARCHITECTURE_CAPS caps = {.IOCoherent = TRUE};

        if (query.pInfo == NULL || query.pData == NULL || query.DataSize != sizeof(caps) ||
            *(const UINT *)query.pInfo != 0 ||
            !disjoint_storage(query.pInfo, sizeof(UINT), query.pData, sizeof(caps)) ||
            !disjoint_storage(args, sizeof(*args), query.pData, sizeof(caps))) {
            return E_INVALIDARG;
        }
        status = ql_dx12_native_memory_architecture((uintptr_t)adapter.pDrvPrivate);
        if (FAILED(status)) {
            return status;
        }
        /* The architecture query above admits a discrete local pool and a
         * host pool whose allocations require HOST_VISIBLE | HOST_COHERENT. */
        *(D3D12DDI_MEMORY_ARCHITECTURE_CAPS *)query.pData = caps;
        return S_OK;
    }
    case D3D12DDICAPS_TYPE_ARCHITECTURE_INFO: {
        /* Lightning exposes an immediate command-stream renderer. Host Vulkan
         * implementation details do not expose a deferred tile architecture. */
        const D3D12DDI_ARCHITECTURE_INFO_DATA caps = {FALSE};
        if (query.DataSize != sizeof(caps)) return E_INVALIDARG;
        *(D3D12DDI_ARCHITECTURE_INFO_DATA *)query.pData = caps;
        return S_OK;
    }
    case D3D12DDICAPS_TYPE_SHADER: {
        D3D12DDI_SHADER_CAPS_0003 caps = {0};

        if (query.pData == NULL || query.DataSize != sizeof(caps)) {
            return E_INVALIDARG;
        }

        status = ql_dx12_native_shader_support((uintptr_t)adapter.pDrvPrivate, &features, &models);

        if (FAILED(status)) {
            return status;
        }

        caps.MinPrecision = D3D12DDI_SHADER_MIN_PRECISION_NONE;

        if (features & QLDX12_NATIVE_MIN_PRECISION_10) {
            caps.MinPrecision |= D3D12DDI_SHADER_MIN_PRECISION_10_BIT;
        }
        if (features & QLDX12_NATIVE_MIN_PRECISION_16) {
            caps.MinPrecision |= D3D12DDI_SHADER_MIN_PRECISION_16_BIT;
        }
        caps.Doubles = (features & QLDX12_NATIVE_DOUBLES) != 0;
        caps.ShaderSpecifiedStencilRef = (features & QLDX12_NATIVE_SHADER_STENCIL_REF) != 0;
        caps.TypedUAVLoadAdditionalFormats = (features & QLDX12_NATIVE_TYPED_UAV_ADDITIONAL_FORMATS) != 0;
        caps.ROVs = (features & QLDX12_NATIVE_RASTERIZER_ORDERED_VIEWS) != 0;
        *(D3D12DDI_SHADER_CAPS_0003 *)query.pData = caps;
        return S_OK;
    }
    case D3D12DDICAPS_TYPE_0011_SHADER_MODELS: {
        D3D12DDI_D3D12_SHADER_MODELS_DATA_0011 descriptor;
        SIZE_T array_bytes;
        UINT capacity;

        if (query.pData == NULL || query.DataSize != sizeof(descriptor)) {
            return E_INVALIDARG;
        }

        descriptor = *(const D3D12DDI_D3D12_SHADER_MODELS_DATA_0011 *)query.pData;

        if (descriptor.pNumShaderModelsSupported == NULL ||
            !disjoint_storage(descriptor.pNumShaderModelsSupported, sizeof(UINT),
                query.pData, sizeof(descriptor)) ||
            !disjoint_storage(descriptor.pNumShaderModelsSupported, sizeof(UINT), args, sizeof(*args))) {
            return E_INVALIDARG;
        }

        capacity = *descriptor.pNumShaderModelsSupported;
        array_bytes = (SIZE_T)capacity * sizeof(D3D12DDI_SHADER_MODEL);

        if (descriptor.pShaderModelsSupported != NULL &&
            !disjoint_storage(descriptor.pNumShaderModelsSupported, sizeof(UINT),
                descriptor.pShaderModelsSupported, array_bytes)) {
            return E_INVALIDARG;
        }

        status = ql_dx12_native_shader_support((uintptr_t)adapter.pDrvPrivate, &features, &models);

        if (FAILED(status)) {
            return status;
        }

        static const D3D12DDI_SHADER_MODEL supported_models[] = {
            D3D12DDI_SHADER_MODEL_5_1_RELEASE_0011,
            D3D12DDI_SHADER_MODEL_6_0_RELEASE_0011,
            D3D12DDI_SHADER_MODEL_6_1_RELEASE_0033,
            D3D12DDI_SHADER_MODEL_6_2_RELEASE_0042,
        };
        _Static_assert(D3D12DDI_SHADER_MODEL_5_1_RELEASE_0011 == QLDX12_NATIVE_SHADER_MODEL_5_1, "SM 5.1 enum parity");
        _Static_assert(D3D12DDI_SHADER_MODEL_6_0_RELEASE_0011 == QLDX12_NATIVE_SHADER_MODEL_6_0, "SM 6.0 enum parity");
        _Static_assert(D3D12DDI_SHADER_MODEL_6_1_RELEASE_0033 == QLDX12_NATIVE_SHADER_MODEL_6_1, "SM 6.1 enum parity");
        _Static_assert(D3D12DDI_SHADER_MODEL_6_2_RELEASE_0042 == QLDX12_NATIVE_SHADER_MODEL_6_2, "SM 6.2 enum parity");
        _Static_assert(sizeof(supported_models) / sizeof(supported_models[0]) == QLDX12_NATIVE_SHADER_MODEL_COUNT, "shader model count parity");

        if (models > QLDX12_NATIVE_SHADER_MODEL_COUNT) {
            return E_NOINTERFACE;
        }
        if (models && descriptor.pShaderModelsSupported) {
            if (capacity < models) {
                *descriptor.pNumShaderModelsSupported = models;
                return DXGI_ERROR_MORE_DATA;
            }
            const SIZE_T written_bytes = (SIZE_T)models * sizeof(D3D12DDI_SHADER_MODEL);
            if (!disjoint_storage(descriptor.pShaderModelsSupported, written_bytes, query.pData, sizeof(descriptor)) ||
                !disjoint_storage(descriptor.pShaderModelsSupported, written_bytes, args, sizeof(*args)) ||
                !disjoint_storage(descriptor.pShaderModelsSupported, written_bytes, descriptor.pNumShaderModelsSupported, sizeof(UINT))) {
                return E_INVALIDARG;
            }
            for (UINT i = 0; i < models; ++i) {
                descriptor.pShaderModelsSupported[i] = supported_models[i];
            }
        }
        *descriptor.pNumShaderModelsSupported = models;
        return S_OK;
    }
    default:
        /* These capabilities require a corresponding native implementation. */
        return E_NOTIMPL;
    }
}

static HRESULT APIENTRY optional_tables(D3D12DDI_HADAPTER adapter,
    UINT32 *entries, D3D12DDI_TABLE_REQUEST *tables)
{
    if (!adapter_live(adapter) || entries == NULL) {
        return E_INVALIDARG;
    }

    (void)tables;
    *entries = 0;
    return S_OK;
}

static HRESULT APIENTRY fill_table(D3D12DDI_HADAPTER adapter,
    D3D12DDI_TABLE_TYPE type, void *table, SIZE_T bytes, UINT table_index,
    D3D12DDI_HRTTABLE runtime_table)
{
    trace_negotiation("FillDDITable", type);
    if (!adapter_live(adapter) || table == NULL || bytes == 0) {
        return E_INVALIDARG;
    }
    if (!ql_dx12_adapter_native_r0_version((uintptr_t)adapter.pDrvPrivate)) {
        return E_NOINTERFACE;
    }

    return ql_dx12_native_fill_r0(adapter, type, table, bytes, table_index, runtime_table);
}

/* Callers provide valid aligned, non-overlapping WDK argument/table storage.
 * Only the hAdapter output is cleared on argument failure. The immutable copied
 * callback/context serves the optional lazy backend query until close succeeds. */
static HRESULT open_adapter(D3D12DDIARG_OPENADAPTER *args, UINT native_r0)
{
    uintptr_t token, runtime;
    D3D12DDI_ADAPTERFUNCS functions = {
        private_device_size, create_device, close_adapter, supported_versions,
        get_caps, optional_tables, fill_table, ql_dx12_native_ddi_destroy_runtime_device
    };

    if (args == NULL) {
        return E_INVALIDARG;
    }

    args->hAdapter.pDrvPrivate = NULL;

    if (args->hRTAdapter.handle == NULL || args->pAdapterCallbacks == NULL ||
        args->pAdapterFuncs == NULL) {
        return E_INVALIDARG;
    }

    if (args->pAdapterCallbacks->pfnQueryAdapterInfoCb == NULL) {
        return E_INVALIDARG;
    }

    /* Copy the callback and runtime adapter handle only. Loader work is lazy and
     * never runs in OpenAdapter12 or DllMain. The runtime keeps its callback code
     * alive until a successful CloseAdapter; busy closes must be retried. */
    runtime = ql_dx12_runtime_create(args->hRTAdapter.handle, args->pAdapterCallbacks->pfnQueryAdapterInfoCb);

    if (runtime == 0) {
        return E_OUTOFMEMORY;
    }

    token = ql_dx12_adapter_open(runtime, native_r0);

    if (token == 0) {
        ql_dx12_runtime_destroy(runtime);
        return E_OUTOFMEMORY;
    }

    *args->pAdapterFuncs = functions;
    args->hAdapter.pDrvPrivate = (void *)token;
    return S_OK;
}

__declspec(dllexport) HRESULT APIENTRY OpenAdapter12(D3D12DDIARG_OPENADAPTER *args)
{
    trace_negotiation("OpenAdapter12", 0);
    return open_adapter(args, QLDX12_NATIVE_R0_MAPPED_RESOURCE_PROFILE);
}

/* Backend-only diagnostics retain their old no-DDI contract separately from
 * the actual Windows loader entry point. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalOpenBackendAdapter(D3D12DDIARG_OPENADAPTER *args)
{
    return open_adapter(args, 0);
}

__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalOpenNativeAdapterR0(
    UINT version, D3D12DDIARG_OPENADAPTER *args)
{
    if (version != QLDX12_R0_DISPATCH_VERSION && version != QLDX12_R0_WDDM_VERSION &&
        version != QLDX12_NATIVE_R0_SHARED_IMAGE_PROFILE &&
        version != QLDX12_NATIVE_R0_SHARED_RESOURCE_PROFILE &&
        version != QLDX12_NATIVE_R0_MAPPED_RESOURCE_PROFILE &&
        version != QLDX12_NATIVE_R0_SCHEDULED_PROFILE) {
        return E_NOINTERFACE;
    }
    return open_adapter(args, version);
}

__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalPrepareNativePagingQueue(
    D3D12DDI_HCOMMANDQUEUE queue, UINT bytes, QLDX12_WDDM_QUEUE_INFO *output)
{
    return ql_dx12_native_ddi_prepare_paging(queue, bytes, output);
}

/* Private versioned observation API, explicitly separate from the official DDI.
 * Call outside DllMain/loader lock while holding the UMD module loaded. Exact-size
 * output is written only on success; no D3D interface or feature level follows. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalQueryBackendSnapshot(
    D3D12DDI_HADAPTER adapter, UINT bytes, QLDX12_BACKEND_SNAPSHOT *snapshot)
{
    return ql_dx12_backend_query((uintptr_t)adapter.pDrvPrivate, bytes, snapshot);
}

/* Private cached inventory; entries is capacity on input and written count on
 * output. Count-only queries return remaining entries, pages report MORE_DATA.
 * Invalid/busy/backend failures preserve output; callers own valid exact storage. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalEnumerateBackendExtensions(
    D3D12DDI_HADAPTER adapter, UINT bytes, UINT start, UINT *entries,
    QLDX12_BACKEND_EXTENSION *extensions)
{
    return ql_dx12_extension_query((uintptr_t)adapter.pDrvPrivate, bytes, start, entries, extensions);
}

/* Sample separately enforced host transport capacity and live UMD storage. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalQueryMemoryBudget(
    D3D12DDI_HADAPTER adapter, UINT bytes, QLDX12_MEMORY_BUDGET *budget)
{
    return ql_dx12_memory_budget_query((uintptr_t)adapter.pDrvPrivate, bytes, budget);
}

/* Private pinned prerequisite evidence, never native device capability reporting. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalQueryBackendRequirement(
    D3D12DDI_HADAPTER adapter, UINT bytes, UINT index, QLDX12_REQUIREMENT_RESULT *result)
{
    return ql_dx12_requirement_query((uintptr_t)adapter.pDrvPrivate, bytes, index, result);
}

/* Real selected Vulkan object initialization, explicitly private. No D3D device
 * storage, supported DDI version, feature level or native table is installed. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalInitializeBackendDevice(
    D3D12DDI_HADAPTER adapter, UINT bytes, QLDX12_DEVICE_RESULT *result)
{
    return ql_dx12_device_initialize((uintptr_t)adapter.pDrvPrivate, bytes, result);
}

/* Private backend operation. A successful empty submit is actual Vulkan queue
 * work, not rendering, a native D3D12 command queue or an OS fence notification. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalBackendQueueOperation(
    D3D12DDI_HADAPTER adapter, const QLDX12_QUEUE_COMMAND *command,
    UINT bytes, QLDX12_QUEUE_REPORT *report)
{
    return ql_dx12_queue_operation((uintptr_t)adapter.pDrvPrivate, command, bytes, report);
}

/* Private backend buffer ownership only; caller storage is valid/aligned. Tokens
 * expose no Vk handles, mapped address, native D3D resource or budget promise. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalCreateBackendBuffer(     D3D12DDI_HADAPTER adapter, const QLDX12_BUFFER_COMMAND *command, UINT bytes, QLDX12_BUFFER_RESULT *result)
{
    return ql_dx12_resource_create((uintptr_t)adapter.pDrvPrivate, command, bytes, result);
}
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalDestroyBackendBuffer(D3D12DDI_HADAPTER adapter, UINT64 token)
{
    return ql_dx12_resource_destroy((uintptr_t)adapter.pDrvPrivate, token);
}
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalWriteBackendBuffer(     D3D12DDI_HADAPTER adapter, UINT64 token, UINT64 offset, UINT bytes, const void *data)
{
    return ql_dx12_resource_copy((uintptr_t)adapter.pDrvPrivate, token, offset, bytes, 1, (void*)data);
}
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalReadBackendBuffer(     D3D12DDI_HADAPTER adapter, UINT64 token, UINT64 offset, UINT bytes, void *data)
{
    return ql_dx12_resource_copy((uintptr_t)adapter.pDrvPrivate, token, offset, bytes, 0, data);
}

/* Owned native-backend diagnostics. These tokens do not create an OS resource
 * or replace the public opened heap/resource callbacks. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalCreateNativeBackendBuffer(
    D3D12DDI_HADAPTER adapter,UINT kind,UINT64 bytes,UINT properties,UINT pool,
    QLDX12_BUFFER_RESULT *result,UINT *blob)
{return ql_dx12_native_buffer_create((uintptr_t)adapter.pDrvPrivate,kind,bytes,properties,pool,result,blob);}
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalNativeBufferSharedAllocation(
    D3D12DDI_HADAPTER adapter,UINT64 token,QLDX12_BUFFER_SHARED_ALLOCATION *allocation)
{return ql_dx12_native_buffer_shared_allocation((uintptr_t)adapter.pDrvPrivate,token,allocation);}
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalImportNativeBackendBuffer(
    D3D12DDI_HADAPTER adapter,UINT blob,const QLDX12_BUFFER_SHARED_ALLOCATION *allocation,
    UINT properties,UINT pool,QLDX12_BUFFER_RESULT *result)
{return ql_dx12_native_buffer_import((uintptr_t)adapter.pDrvPrivate,blob,allocation,properties,pool,result);}
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalMapNativeBackendBuffer(
    D3D12DDI_HADAPTER adapter,UINT64 token,void **pointer)
{return ql_dx12_native_buffer_map((uintptr_t)adapter.pDrvPrivate,token,pointer);}
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalUnmapNativeBackendBuffer(D3D12DDI_HADAPTER adapter,UINT64 token)
{return ql_dx12_native_buffer_unmap((uintptr_t)adapter.pDrvPrivate,token);}
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalDestroyNativeBackendBuffer(D3D12DDI_HADAPTER adapter,UINT64 token)
{return ql_dx12_native_buffer_destroy((uintptr_t)adapter.pDrvPrivate,token);}

/* Explicitly experimental partial native function bundle. Contains genuine WDK
 * device/allocator callback types, never a complete mandatory native core table.
 * Runtime storage and callback lifetime obligations are in native_objects.h. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalGetNativeObjectFunctions(
    UINT version, UINT bytes, QLDX12_NATIVE_OBJECT_FUNCTIONS *functions)
{
    return ql_dx12_native_object_functions(version, bytes, functions);
}

/* Synchronous teardown for one confirmed-removed runtime generation.
 * Use outside loader-lock contexts. The private device owner remains retryable
 * when any exact child or actual GPU drain still blocks retirement. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalRetireLostNativeDevice(
    D3D12DDI_HDEVICE device)
{
    return ql_dx12_native_retire_lost_device(device);
}

/* Private backend copy execution, independent of native D3D12 list submission. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalCopyBackendBuffer(
    D3D12DDI_HADAPTER adapter, const QLDX12_TRANSFER_COMMAND *command,
    UINT bytes, QLDX12_QUEUE_REPORT *report)
{
    return ql_dx12_transfer_operation((uintptr_t)adapter.pDrvPrivate, command, bytes, report);
}

/* CPU-only private compiler operation. No DDI version/shader cap is advertised,
 * and GetCaps never invokes it. Rust bounds inputs; loader owns module lifetime. */
extern HRESULT ql_dx12_shader_compile(const void *input, SIZE_T bytes, UINT stage,
    void *output, SIZE_T capacity, SIZE_T *required);
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalCompileShader(
    const void *input, SIZE_T bytes, UINT stage, void *output, SIZE_T capacity,
    SIZE_T *required)
{
    return ql_dx12_shader_compile(input, bytes, stage, output, capacity, required);
}

/* Experimental ownership/map subset; native public tables remain gated. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalGetNativeResourceFunctions(
    UINT version, UINT bytes, QLDX12_NATIVE_RESOURCE_FUNCTIONS *functions)
{
    return ql_dx12_native_resource_functions(version, bytes, functions);
}

/* Private experimental root/shader ownership bundle; no native table promotion. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalGetNativeShaderFunctions(
    UINT version, UINT bytes, QLDX12_NATIVE_SHADER_FUNCTIONS *output)
{
    return ql_dx12_native_shader_functions(version, bytes, output);
}

/* Private bounded COPY workflow; complete public native interface remains gated. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalGetNativeCommandFunctions(
    UINT version, UINT bytes, QLDX12_NATIVE_COMMAND_FUNCTIONS *output)
{
    return ql_dx12_native_command_functions(version, bytes, output);
}

/* Private compute pipeline ownership; native interface/dispatch remain gated. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalGetNativePipelineFunctions(
    UINT version, UINT bytes, QLDX12_NATIVE_PIPELINE_FUNCTIONS *output)
{
    return ql_dx12_native_pipeline_functions(version, bytes, output);
}

/* Separate private resource-free COMPUTE bundle; COPY ABI remains unchanged. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalGetNativeComputeCommandFunctions(
    UINT version, UINT bytes, QLDX12_NATIVE_COMPUTE_COMMAND_FUNCTIONS *output)
{
    return ql_dx12_native_compute_command_functions(version, bytes, output);
}

__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalGetNativeCommandResetFunctions(
    UINT version, UINT bytes, QLDX12_NATIVE_COMMAND_RESET_FUNCTIONS *output)
{
    return ql_dx12_native_command_reset_functions(version, bytes, output);
}

__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalGetNativePixelShaderFunctions(
    UINT version, UINT bytes, QLDX12_NATIVE_PIXEL_SHADER_FUNCTIONS *output)
{
    return ql_dx12_native_pixel_shader_functions(version, bytes, output);
}

__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalGetNativeFixedStateFunctions(
    UINT version, UINT bytes, QLDX12_NATIVE_FIXED_STATE_FUNCTIONS *output)
{
    return ql_dx12_native_fixed_state_functions(version, bytes, output);
}

__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalGetNativeGraphicsPipelineFunctions(
    UINT version, UINT bytes, QLDX12_NATIVE_GRAPHICS_PIPELINE_FUNCTIONS *output)
{
    return ql_dx12_native_graphics_pipeline_functions(version, bytes, output);
}

__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalGetNativeDirectCommandFunctions(
    UINT version, UINT bytes, QLDX12_NATIVE_DIRECT_COMMAND_FUNCTIONS *output)
{
    return ql_dx12_native_direct_command_functions(version, bytes, output);
}

__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalGetNativeImageFunctions(
    UINT version, UINT bytes, QLDX12_NATIVE_IMAGE_FUNCTIONS *output)
{
    return ql_dx12_native_image_functions(version, bytes, output);
}

/* Private CPU-only RTV ownership; public native device tables remain gated. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalGetNativeDescriptorFunctions(
    UINT version, UINT bytes, QLDX12_NATIVE_DESCRIPTOR_FUNCTIONS *output)
{
    return ql_dx12_native_descriptor_functions(version, bytes, output);
}

/* Private genuine RTV binding/clear callbacks; public device tables stay gated. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalGetNativeRenderTargetCommandFunctions(
    UINT version, UINT bytes, QLDX12_NATIVE_RENDER_TARGET_COMMAND_FUNCTIONS *output)
{
    return ql_dx12_native_render_target_command_functions(version, bytes, output);
}

__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalGetNativeImageTransitionCommandFunctions(
    UINT version, UINT bytes, QLDX12_NATIVE_IMAGE_TRANSITION_COMMAND_FUNCTIONS *output)
{
    return ql_dx12_native_image_transition_command_functions(version, bytes, output);
}

__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalGetNativeImageReadbackCommandFunctions(
    UINT version, UINT bytes, QLDX12_NATIVE_IMAGE_READBACK_COMMAND_FUNCTIONS *output)
{
    return ql_dx12_native_image_readback_command_functions(version, bytes, output);
}

/* Private genuine R0 draw callback; public native tables remain gated. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalGetNativeDrawCommandFunctions(
    UINT version, UINT bytes, QLDX12_NATIVE_DRAW_COMMAND_FUNCTIONS *output)
{
    return ql_dx12_native_draw_command_functions(version, bytes, output);
}

__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalGetNativeImageUploadCommandFunctions(
    UINT version, UINT bytes, QLDX12_NATIVE_IMAGE_UPLOAD_COMMAND_FUNCTIONS *output)
{
    return ql_dx12_native_image_upload_command_functions(version, bytes, output);
}


__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalGetNativeFenceFunctions(
    UINT version, UINT bytes, void *output)
{
    return ql_dx12_native_fence_functions(version, bytes, output);
}

int32_t ql_dx12_native_selected_layer_output(uintptr_t);

/* Explicit diagnostics only: official GetCaps never loads this compiler probe. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalQueryNativeCapabilityStatus(
    D3D12DDI_HADAPTER adapter, UINT version, UINT bytes, QLDX12_NATIVE_CAPABILITY_STATUS *output)
{
    QLDX12_NATIVE_CAPABILITY_STATUS report;
    uint32_t stages = 0, features = 0;
    if (version != QLDX12_NATIVE_CAPABILITY_STATUS_VERSION || bytes != sizeof(report) ||
        !ql_dx12_native_output_available((uintptr_t)output, sizeof(report))) return E_INVALIDARG;
    HRESULT status = ql_dx12_native_capability_status((uintptr_t)adapter.pDrvPrivate, sizeof(report), &report);
    if (FAILED(status)) return status;
    if (SUCCEEDED(ql_dx12_shader_native_profile(&stages, &features))) {
        report.bounded_native_stage_mask = stages;
        report.compiler_vertex_layer = (features & QL_SHADER_NATIVE_FEATURE_VERTEX_LAYER) != 0;
        status = ql_dx12_native_selected_layer_output((uintptr_t)adapter.pDrvPrivate);
        if (FAILED(status)) return status;
        report.selected_vertex_layer = report.compiler_vertex_layer && status;
    } else {
        report.blockers |= QLDX12_NATIVE_MISSING_COMPILER;
        report.highest_native_pipeline_level=0;
        report.public_runtime_ready=0;
    }
    *output = report;
    return S_OK;
}

/* Owned image diagnostics share the production registry and cleanup path.
 * They do not claim a public Windows resource or perform queue ownership handoff. */
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalQueryNativeBackendImage(
    D3D12DDI_HADAPTER adapter,const QLDX12_NATIVE_IMAGE_REQUEST *request,UINT mips,
    QLDX12_NATIVE_IMAGE_REQUIREMENTS *requirements)
{return ql_dx12_native_image_query_mips((uintptr_t)adapter.pDrvPrivate,request,mips,requirements);}
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalCreateNativeBackendImage(
    D3D12DDI_HADAPTER adapter,const QLDX12_NATIVE_IMAGE_REQUEST *request,UINT mips,UINT64 bytes,
    QLDX12_NATIVE_IMAGE_RESULT *result,UINT *blob)
{return ql_dx12_native_image_create_mips((uintptr_t)adapter.pDrvPrivate,request,mips,bytes,result,blob);}
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalCreatePlacedNativeBackendImage(
    D3D12DDI_HADAPTER adapter,UINT64 heap,UINT64 offset,const QLDX12_NATIVE_IMAGE_REQUEST *request,UINT mips,
    QLDX12_NATIVE_IMAGE_RESULT *result)
{return ql_dx12_native_image_create_placed_mips((uintptr_t)adapter.pDrvPrivate,heap,offset,request,mips,result);}
HRESULT ql_dx12_native_heap_buffer_create(uintptr_t,UINT,UINT64,UINT,UINT,QLDX12_BUFFER_RESULT*,UINT*);
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalCreateNativeBackendHeapBuffer(
    D3D12DDI_HADAPTER adapter,UINT64 bytes,QLDX12_BUFFER_RESULT *result)
{return ql_dx12_native_heap_buffer_create((uintptr_t)adapter.pDrvPrivate,QLDX12_BUFFER_DEFAULT,bytes,0,1,result,NULL);}

HRESULT ql_dx12_native_image_initialize(uintptr_t,UINT64,QLDX12_NATIVE_TRANSFER_RESULT*);
HRESULT ql_dx12_native_image_ready(uintptr_t,UINT64);
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalNativeImageReady(D3D12DDI_HADAPTER adapter,UINT64 image)
{return ql_dx12_native_image_ready((uintptr_t)adapter.pDrvPrivate,image);}
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalInitializeNativeBackendImage(
    D3D12DDI_HADAPTER adapter,UINT64 image,QLDX12_NATIVE_TRANSFER_RESULT *result)
{return ql_dx12_native_image_initialize((uintptr_t)adapter.pDrvPrivate,image,result);}

__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalNativeImageSharedAllocation(
    D3D12DDI_HADAPTER adapter,UINT64 token,QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION *facts)
{return ql_dx12_native_image_shared_allocation((uintptr_t)adapter.pDrvPrivate,token,facts);}
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalImportNativeBackendImage(
    D3D12DDI_HADAPTER adapter,UINT blob,const QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION *facts,QLDX12_NATIVE_IMAGE_RESULT *result)
{return ql_dx12_native_image_import((uintptr_t)adapter.pDrvPrivate,blob,facts,result);}
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalDestroyNativeBackendImage(D3D12DDI_HADAPTER adapter,UINT64 token)
{return ql_dx12_native_image_destroy((uintptr_t)adapter.pDrvPrivate,token);}
