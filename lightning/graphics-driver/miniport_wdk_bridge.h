/* Module: lightning.graphics_driver.miniport_wdk_bridge
 * Purpose: Minimal WDK `<d3dkmddi.h>` bitfield-struct marshalers delegating 100% of
 * miniport query/contracts policy to `#![no_std]` Rust (`miniport_policy.rs` + `lightning_contracts`).
 * Created: 2026-12-24
 * Architecture: Replaces standalone `miniport_query.c` and `miniport_contracts.c`.
 * Direct WDDM DDIs with no `<d3dkmddi.h>` bitfield layouts (`QlgMiniportUnload`,
 * `QlgMiniportNoDisplayReset`, `QlgMiniportInterface`, `QlgMiniportAcpi`,
 * `QlgMiniportCalibrateGpuClock`) are exported directly from Rust `policy.lib`.
 */
#pragma once
#include "miniport.h"

#ifdef QLG_DEFINE_QUERY_BRIDGE
NTSTATUS APIENTRY QlgMiniportQuery(HANDLE handle, const DXGKARG_QUERYADAPTERINFO *args)
{
    QLG_MINIPORT *miniport = handle;
    int32_t kind;

    if (!miniport || !args || !args->pOutputData)
        return STATUS_INVALID_PARAMETER;
    if (args->Type != DXGKQAITYPE_UMDRIVERPRIVATE)
        return QlgMiniportQueryContracts(miniport, args);

    kind = qlga_classify_private_query(args->pInputData, args->InputDataSize, args->OutputDataSize);
    switch (kind) {
    case QLGA_PRIVATE_QUERY_KIND_IDENTITY:
        if (!miniport->started || miniport->stopping ||
            !qlga_write_adapter_identity(miniport->adapter_luid.LowPart,
                                         miniport->adapter_luid.HighPart, args->pOutputData))
            return STATUS_DEVICE_NOT_READY;
        return STATUS_SUCCESS;
    case QLGA_PRIVATE_QUERY_KIND_BLOB_BUDGET: {
        QLGA_BLOB_BUDGET budget = {0};
        NTSTATUS status = QlgMiniportVenusBudget(miniport, &budget);
        if (status == STATUS_SUCCESS) {
            qlga_stamp_blob_budget(&budget);
            RtlCopyMemory(args->pOutputData, &budget, sizeof(budget));
        }
        return status;
    }
    case QLGA_PRIVATE_QUERY_KIND_DIAGNOSTICS: {
        QLGA_STARTUP_DIAGNOSTICS diagnostics;
        QlgMiniportDiagnosticSnapshot(miniport, &diagnostics);
        RtlCopyMemory(args->pOutputData, &diagnostics, sizeof(diagnostics));
        return STATUS_SUCCESS;
    }
    case QLGA_PRIVATE_QUERY_KIND_INFO:
        if (!miniport->started || miniport->stopping)
            return STATUS_DEVICE_NOT_READY;
        qlga_write_adapter_info(args->pOutputData);
        return STATUS_SUCCESS;
    case QLGA_PRIVATE_QUERY_NOT_SUPPORTED:
        return STATUS_NOT_SUPPORTED;
    default:
        return STATUS_INVALID_PARAMETER;
    }
}
#endif

#ifdef QLG_DEFINE_CONTRACTS_BRIDGE
#include "internal.h"
#include "native_history.h"
_Static_assert(sizeof(DXGK_HISTORY_BUFFER_HEADER) == offsetof(QLG_NATIVE_HISTORY_HEADER, precision),
               "Windows history private-data offset");

NTSTATUS QlgMiniportIoRequest(void *context, ULONG source, VIDEO_REQUEST_PACKET *request)
{
    UNREFERENCED_PARAMETER(source);
    if (!context || !request)
        return STATUS_INVALID_PARAMETER;
    if (request->StatusBlock) {
        request->StatusBlock->Status = STATUS_SUCCESS;
        request->StatusBlock->Information = 0;
    }
    return STATUS_SUCCESS;
}

NTSTATUS APIENTRY QlgMiniportEscape(HANDLE context, const DXGKARG_ESCAPE *args)
{
    QLG_MINIPORT *miniport = context;
    return (!miniport || !args) ? STATUS_INVALID_PARAMETER : QlgMiniportVenusEscape(miniport, args);
}

static NTSTATUS qlg_marshal_query_segment(QLG_MINIPORT *miniport,
                                          const DXGKARG_QUERYADAPTERINFO *args)
{
    QLG_SEGMENT_PAGING_SPEC spec;
    DXGK_SEGMENTDESCRIPTOR segments[QLM_APERTURE_SEGMENT] = {{0}};
    UINT index;
    NTSTATUS status;

#if QLG_WDDM2
    qlg_build_segment_paging_spec(1, &spec);
#else
    qlg_build_segment_paging_spec(0, &spec);
#endif
    status = QlgLifecycleQuerySegment(&miniport->lifecycle, &segments[QLM_MEMORY_SEGMENT - 1]);
    if (status != STATUS_SUCCESS)
        return status;
    segments[QLM_APERTURE_SEGMENT - 1].Size = (SIZE_T)spec.aperture_bytes;
    segments[QLM_APERTURE_SEGMENT - 1].CommitLimit = (SIZE_T)spec.aperture_bytes;
    segments[QLM_APERTURE_SEGMENT - 1].Flags.Aperture = TRUE;
    segments[QLM_APERTURE_SEGMENT - 1].Flags.CacheCoherent = TRUE;

    if (args->Type == DXGKQAITYPE_QUERYSEGMENT) {
        DXGK_QUERYSEGMENTOUT *output = args->pOutputData;
        status = qlg_check_query_buffer(0, 0, args->OutputDataSize, sizeof(*output));
        if (status != STATUS_SUCCESS)
            return status;
        if (output->pSegmentDescriptor) {
            if (output->NbSegment < spec.segment_count)
                return STATUS_BUFFER_TOO_SMALL;
            RtlCopyMemory(output->pSegmentDescriptor, segments, sizeof(segments));
        }
        output->NbSegment = spec.segment_count;
        output->PagingBufferSegmentId = spec.paging_buffer_segment_id;
        output->PagingBufferSize = spec.paging_buffer_size;
        output->PagingBufferPrivateDataSize = spec.paging_buffer_private_data_size;
        return STATUS_SUCCESS;
    }
    if (args->Type == DXGKQAITYPE_QUERYSEGMENT3) {
        DXGK_QUERYSEGMENTOUT3 *output = args->pOutputData;
        status = qlg_check_query_buffer(0, 0, args->OutputDataSize, sizeof(*output));
        if (status != STATUS_SUCCESS)
            return status;
        if (output->pSegmentDescriptor) {
            DXGK_SEGMENTDESCRIPTOR3 *desc = output->pSegmentDescriptor;
            if (output->NbSegment < spec.segment_count)
                return STATUS_BUFFER_TOO_SMALL;
            for (index = 0; index < spec.segment_count; ++index) {
                RtlZeroMemory(&desc[index], sizeof(*desc));
                desc[index].Flags = segments[index].Flags;
                desc[index].BaseAddress = segments[index].BaseAddress;
                desc[index].CpuTranslatedAddress = segments[index].CpuTranslatedAddress;
                desc[index].Size = segments[index].Size;
                desc[index].CommitLimit = segments[index].CommitLimit;
            }
        }
        output->NbSegment = spec.segment_count;
        output->PagingBufferSegmentId = spec.paging_buffer_segment_id;
        output->PagingBufferSize = spec.paging_buffer_size;
        output->PagingBufferPrivateDataSize = spec.paging_buffer_private_data_size;
        return STATUS_SUCCESS;
    }
#if QLG_WDDM2
    if (args->Type == DXGKQAITYPE_QUERYSEGMENT4) {
        DXGK_QUERYSEGMENTOUT4 *output = args->pOutputData;
        status = qlg_check_query_buffer(0, 0, args->OutputDataSize, sizeof(*output));
        if (status != STATUS_SUCCESS)
            return status;
        if (output->pSegmentDescriptor) {
            SIZE_T stride = output->SegmentDescriptorStride ? output->SegmentDescriptorStride
                                                            : sizeof(DXGK_SEGMENTDESCRIPTOR4);
            if (output->NbSegment < spec.segment_count || stride < sizeof(DXGK_SEGMENTDESCRIPTOR4))
                return STATUS_BUFFER_TOO_SMALL;
            for (index = 0; index < spec.segment_count; ++index) {
                DXGK_SEGMENTDESCRIPTOR4 *desc =
                    (DXGK_SEGMENTDESCRIPTOR4 *)(output->pSegmentDescriptor + index * stride);
                RtlZeroMemory(desc, sizeof(*desc));
                desc->Flags = segments[index].Flags;
                desc->BaseAddress = segments[index].BaseAddress;
                desc->CpuTranslatedAddress = segments[index].CpuTranslatedAddress;
                desc->Size = segments[index].Size;
                desc->CommitLimit = segments[index].CommitLimit;
            }
        } else {
            output->SegmentDescriptorStride = sizeof(DXGK_SEGMENTDESCRIPTOR4);
        }
        output->NbSegment = spec.segment_count;
        output->PagingBufferSegmentId = spec.paging_buffer_segment_id;
        output->PagingBufferSize = spec.paging_buffer_size;
        output->PagingBufferPrivateDataSize = spec.paging_buffer_private_data_size;
        return STATUS_SUCCESS;
    }
#endif
    return STATUS_NOT_SUPPORTED;
}

NTSTATUS QlgMiniportQueryContracts(QLG_MINIPORT *miniport, const DXGKARG_QUERYADAPTERINFO *args)
{
    NTSTATUS status;
    if (!miniport->started || miniport->stopping)
        return STATUS_DEVICE_NOT_READY;

    switch (args->Type) {
    case DXGKQAITYPE_64BITONLYCAPS: {
        DXGK_64_BIT_ONLY_CAPS *caps = args->pOutputData;
        status = qlg_check_query_buffer(args->InputDataSize, 1, args->OutputDataSize, sizeof(*caps));
        if (status != STATUS_SUCCESS)
            return status;
        RtlZeroMemory(caps, sizeof(*caps));
        caps->SupportsOnly64Bit = FALSE;
        return STATUS_SUCCESS;
    }
    case DXGKQAITYPE_QUERYSEGMENT:
    case DXGKQAITYPE_QUERYSEGMENT3:
#if QLG_WDDM2
    case DXGKQAITYPE_QUERYSEGMENT4:
#endif
        return qlg_marshal_query_segment(miniport, args);
    case DXGKQAITYPE_DRIVERCAPS: {
        DXGK_DRIVERCAPS *caps = args->pOutputData;
        QLG_DRIVER_CAPS_SPEC spec;
        status = qlg_check_query_buffer(0, 0, args->OutputDataSize, sizeof(*caps));
        if (status != STATUS_SUCCESS)
            return status;
        RtlZeroMemory(caps, sizeof(*caps));
#if QLG_WDDM2
        qlg_build_driver_caps_spec(1, &spec);
#else
        qlg_build_driver_caps_spec(0, &spec);
#endif
        caps->HighestAcceptableAddress.QuadPart = spec.highest_acceptable_address;
        caps->ApertureSegmentCommitLimit = (SIZE_T)spec.aperture_segment_commit_limit;
        caps->MaxAllocationListSlotId = spec.max_allocation_list_slot_id;
        caps->InterruptMessageNumber = spec.interrupt_message_number;
        caps->FlipCaps.FlipOnVSyncMmIo = (BOOLEAN)spec.flip_on_vsync_mmio;
        caps->SupportNonVGA = (BOOLEAN)spec.support_non_vga;
        caps->PresentationCaps.NoScreenToScreenBlt = (BOOLEAN)spec.no_screen_to_screen_blt;
        caps->PresentationCaps.NoOverlapScreenBlt = (BOOLEAN)spec.no_overlap_screen_blt;
        caps->PresentationCaps.MaxTextureWidthShift = spec.max_texture_shift;
        caps->PresentationCaps.MaxTextureHeightShift = spec.max_texture_shift;
        caps->SchedulingCaps.MultiEngineAware = spec.multi_engine_aware;
        caps->SchedulingCaps.CancelCommandAware = spec.cancel_command_aware;
        caps->SchedulingCaps.PreemptionAware = spec.preemption_aware;
        caps->GpuEngineTopology.NbAsymetricProcessingNodes = spec.nb_asymmetric_nodes;
        caps->PreemptionCaps.GraphicsPreemptionGranularity =
            D3DKMDT_GRAPHICS_PREEMPTION_DMA_BUFFER_BOUNDARY;
        caps->PreemptionCaps.ComputePreemptionGranularity =
            D3DKMDT_COMPUTE_PREEMPTION_DMA_BUFFER_BOUNDARY;
        caps->SupportPerEngineTDR = (BOOLEAN)spec.support_per_engine_tdr;
#if QLG_WDDM2
#if DXGKDDI_INTERFACE_VERSION >= DXGKDDI_INTERFACE_VERSION_WDDM2_2
        caps->WDDMVersion = DXGKDDI_WDDMv2_2;
#else
        caps->WDDMVersion = DXGKDDI_WDDMv2;
#endif
        caps->MemoryManagementCaps.VirtualAddressingSupported = spec.virtual_addressing;
        caps->MemoryManagementCaps.GpuMmuSupported = spec.gpu_mmu;
        caps->MemoryManagementCaps.SectionBackedPrimary = spec.section_backed_primary;
        caps->MemoryManagementCaps.PagingNode = spec.paging_node;
#else
        caps->WDDMVersion = DXGKDDI_WDDMv1_3;
#endif
        QlgCursorCaps(miniport, caps);
        return STATUS_SUCCESS;
    }
#if QLG_WDDM2
    case DXGKQAITYPE_DISPLAY_DRIVERCAPS_EXTENSION: {
        DXGK_DISPLAY_DRIVERCAPS_EXTENSION *caps = args->pOutputData;
        status = qlg_check_query_buffer(0, 0, args->OutputDataSize, sizeof(*caps));
        if (status != STATUS_SUCCESS)
            return status;
        RtlZeroMemory(caps, sizeof(*caps));
        return STATUS_SUCCESS;
    }
#endif
    case DXGKQAITYPE_NUMPOWERCOMPONENTS:
        status = qlg_check_query_buffer(0, 0, args->OutputDataSize, sizeof(UINT));
        if (status != STATUS_SUCCESS)
            return status;
        *(UINT *)args->pOutputData = 0;
        return STATUS_SUCCESS;
    case DXGKQAITYPE_HISTORYBUFFERPRECISION:
        status = qlg_check_query_buffer(0, 0, args->OutputDataSize,
                                        sizeof(DXGKARG_HISTORYBUFFERPRECISION));
        if (status != STATUS_SUCCESS)
            return status;
        ((DXGKARG_HISTORYBUFFERPRECISION *)args->pOutputData)->PrecisionBits = 0;
        return STATUS_SUCCESS;
    default:
#if QLG_WDDM2
        return QlgWddm2Query(miniport, args);
#else
        return STATUS_NOT_SUPPORTED;
#endif
    }
}

NTSTATUS APIENTRY QlgMiniportPatch(HANDLE handle, const DXGKARG_PATCH *args)
{
    QLG_MINIPORT *miniport = handle;
    QLG_ADAPTER *adapter;
    if (!miniport || !args || !(adapter = miniport->lifecycle.adapter))
        return STATUS_DEVICE_NOT_READY;
    return args->Flags.Paging ? QlgPagingPatch(QlgAdapterPaging(adapter), args)
                              : QlgDisplayPatch(args);
}

NTSTATUS APIENTRY QlgMiniportDescribeAllocation(HANDLE handle, DXGKARG_DESCRIBEALLOCATION *args)
{
    QLG_MINIPORT *miniport = handle;
    QLG_OBJECT *allocation;
    if (!miniport || !args || !(allocation = args->hAllocation) ||
        allocation->kind != QLG_KIND_ALLOCATION ||
        allocation->adapter != miniport->lifecycle.adapter)
        return STATUS_INVALID_PARAMETER;
    InterlockedIncrement(&miniport->display.counters[QLG_DISPLAY_DESCRIBE_CALLS]);
    InterlockedExchange(&miniport->display.counters[QLG_DISPLAY_DESCRIBE_LAST],
                        qlg_describe_last_tag(allocation->width, allocation->height));
    args->Width = allocation->width;
    args->Height = allocation->height;
    args->Format = (D3DDDIFORMAT)qlg_describe_allocation_format(
        allocation->primary_format, allocation->resource_kind, allocation->format);
    args->MultisampleMethod.NumSamples = 1;
    args->MultisampleMethod.NumQualityLevels = 0;
    args->RefreshRate.Numerator = allocation->refresh_numerator;
    args->RefreshRate.Denominator = qlg_describe_refresh_denominator(allocation->refresh_denominator);
    args->PrivateDriverFormatAttribute = 0;
    args->Rotation = D3DDDI_ROTATION_IDENTITY;
    return STATUS_SUCCESS;
}

NTSTATUS APIENTRY QlgMiniportStandardAllocation(HANDLE handle,
                                                DXGKARG_GETSTANDARDALLOCATIONDRIVERDATA *args)
{
    QLG_ALLOCATION_DESC description = {0};
    UINT32 kind, width, height, primary_format = 0, refresh_num = 0, refresh_den = 0;
    if (!args || args->PhysicalAdapterIndex)
        return STATUS_NOT_SUPPORTED;
    if (handle)
        InterlockedExchange(&((QLG_MINIPORT *)handle)->display.counters[QLG_DISPLAY_STANDARD_TYPE],
                            (LONG)args->StandardAllocationType);
    if (args->StandardAllocationType == D3DKMDT_STANDARDALLOCATION_STAGINGSURFACE &&
        args->pCreateStagingSurfaceData) {
        kind = QLG_RESOURCE_RGBA8;
        width = args->pCreateStagingSurfaceData->Width;
        height = args->pCreateStagingSurfaceData->Height;
    } else if (args->StandardAllocationType == D3DKMDT_STANDARDALLOCATION_SHADOWSURFACE &&
               args->pCreateShadowSurfaceData) {
        kind = QLG_RESOURCE_RGBA8;
        width = args->pCreateShadowSurfaceData->Width;
        height = args->pCreateShadowSurfaceData->Height;
    } else if (args->StandardAllocationType == D3DKMDT_STANDARDALLOCATION_SHAREDPRIMARYSURFACE &&
               args->pCreateSharedPrimarySurfaceData) {
        D3DKMDT_SHAREDPRIMARYSURFACEDATA *primary = args->pCreateSharedPrimarySurfaceData;
        if (primary->Format != D3DDDIFMT_A8R8G8B8 && primary->Format != D3DDDIFMT_X8R8G8B8)
            return STATUS_NOT_SUPPORTED;
        kind = QLG_RESOURCE_SHARED_PRIMARY;
        width = primary->Width;
        height = primary->Height;
        primary_format = (UINT32)primary->Format;
        refresh_num = primary->RefreshRate.Numerator;
        refresh_den = primary->RefreshRate.Denominator;
    } else {
        return STATUS_NOT_SUPPORTED;
    }
    if (!qlg_build_standard_allocation(kind, width, height, primary_format, refresh_num,
                                       refresh_den, &description))
        return STATUS_INVALID_PARAMETER;
    if (args->pAllocationPrivateDriverData &&
        args->AllocationPrivateDriverDataSize < sizeof(description))
        return STATUS_BUFFER_TOO_SMALL;
    args->AllocationPrivateDriverDataSize = sizeof(description);
    args->ResourcePrivateDriverDataSize = 0;
    if (args->StandardAllocationType == D3DKMDT_STANDARDALLOCATION_STAGINGSURFACE)
        args->pCreateStagingSurfaceData->Pitch = description.pitch;
    if (args->StandardAllocationType == D3DKMDT_STANDARDALLOCATION_SHADOWSURFACE)
        args->pCreateShadowSurfaceData->Pitch = description.pitch;
    if (args->pAllocationPrivateDriverData)
        RtlCopyMemory(args->pAllocationPrivateDriverData, &description, sizeof(description));
    return STATUS_SUCCESS;
}

NTSTATUS APIENTRY QlgMiniportNodeMetadata(HANDLE handle, UINT ordinal,
                                          DXGKARG_GETNODEMETADATA *args)
{
    NTSTATUS status;
    UNREFERENCED_PARAMETER(handle);
    if (!args)
        return STATUS_INVALID_PARAMETER;
    RtlZeroMemory(args, sizeof(*args));
    status = qlg_node_metadata_fill_name(
        ordinal, (uint16_t *)args->FriendlyName,
        (uint32_t)(sizeof(args->FriendlyName) / sizeof(args->FriendlyName[0])));
    if (status == STATUS_SUCCESS)
        args->EngineType = DXGK_ENGINE_TYPE_3D;
    return status;
}

void QlgMiniportDiagnosticSnapshot(QLG_MINIPORT *miniport, QLGA_STARTUP_DIAGNOSTICS *output)
{
    qlga_write_startup_diagnostics(
        (UINT32)InterlockedCompareExchange(&miniport->start_stage, 0, 0),
        (INT32)InterlockedCompareExchange(&miniport->start_status, 0, 0),
        (INT32)InterlockedCompareExchange(&miniport->cleanup_status, 0, 0),
        (UINT32)InterlockedCompareExchange(&miniport->interrupt_count, 0, 0),
        (UINT32)InterlockedCompareExchange(&miniport->dpc_count, 0, 0),
        (UINT32)InterlockedCompareExchange(&miniport->diagnostic_pnp_flags, 0, 0),
        (UINT32)(InterlockedCompareExchange(&miniport->interrupts_ready, 0, 0) != 0),
        output);
}

NTSTATUS APIENTRY QlgMiniportDebug(HANDLE handle, const DXGKARG_COLLECTDBGINFO *args)
{
    QLG_MINIPORT *miniport = handle;
    QLGA_STARTUP_DIAGNOSTICS diagnostics;
    if (!miniport || !args || !args->pBuffer || args->BufferSize < sizeof(diagnostics))
        return STATUS_BUFFER_TOO_SMALL;
    QlgMiniportDiagnosticSnapshot(miniport, &diagnostics);
    RtlCopyMemory(args->pBuffer, &diagnostics, sizeof(diagnostics));
    return STATUS_SUCCESS;
}

NTSTATUS APIENTRY QlgMiniportFormatHistoryBuffer(HANDLE context, DXGKARG_FORMATHISTORYBUFFER *args)
{
    UINT written = 0, precision = 0, next = 0;
    NTSTATUS status;
    if (!context || !args)
        return STATUS_INVALID_PARAMETER;
    status = qlg_format_history_buffer((const uint8_t *)args->pHistoryBuffer, args->HistoryBufferSize,
                                       args->pFormattedBuffer, args->FormattedBufferSize,
                                       args->Offset, &written, &precision, &next);
    if (status != STATUS_SUCCESS)
        return status;
    args->NumTimestamps = written;
    args->Precision.PrecisionBits = precision;
    args->Offset = next;
    return STATUS_SUCCESS;
}
#endif
