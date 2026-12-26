/* Module: lightning.graphics_driver.scheduler
 * Purpose: Marshal the mandatory submission, fence and TDR DDIs onto the engine.
 * Created: 2026-10-09
 * Architecture: Dxgkrnl paging batches, null-context switches and CPU present
 * packets and staged native jobs reach the engine. Ordinary Vulkan protocol
 * preparation retains its Escape path. Native fences retire after actual GPU
 * completion; a joined CPU worker alone cannot release in-flight native pins.
 */
#include "internal.h"
#include "engine.h"
#include "../guest-vulkan/native_job.h"

/* Legacy Render translation is unavailable. Native WDDM2 submits an immutable
 * job ticket through the virtual command path; ordinary Vulkan uses Escape. */
NTSTATUS APIENTRY QlgRender(HANDLE handle, DXGKARG_RENDER *args)
{
    UNREFERENCED_PARAMETER(handle);
    UNREFERENCED_PARAMETER(args);
    return STATUS_NOT_SUPPORTED;
}

NTSTATUS APIENTRY QlgSubmitCommand(HANDLE handle, const DXGKARG_SUBMITCOMMAND *args)
{
    QLG_ADAPTER *adapter = handle;

    if (!adapter->engine)
        return STATUS_DEVICE_NOT_READY;

    if (args->Flags.ContextSwitch)
        return QlgEngineSubmitSwitch(adapter->engine, args);
    if (args->Flags.Paging)
        return QlgEngineSubmitPaging(adapter->engine, args);
    if(args->hContext && args->DmaBufferSize &&
       ((QLG_OBJECT*)args->hContext)->native_queue_token)
        return QlgEngineSubmitNative(adapter->engine,args);
    return QlgEngineSubmitPresent(adapter->engine, args);
}

/* Native software-queued packets already own staged payloads. Cancel only
 * that kernel copy; never claim,execute or complete the canceled GPU work.
 * Legacy present/null packets retain their existing no-resource cleanup. */
NTSTATUS APIENTRY QlgCancelCommand(HANDLE handle, const DXGKARG_CANCELCOMMAND *args)
{
    QLG_ADAPTER *adapter=handle;
    if(!adapter || !args)return STATUS_INVALID_PARAMETER;
    QLG_OBJECT *context=args->hContext;
    if(!context || !context->native_queue_token)return STATUS_SUCCESS;
    if(context->kind!=QLG_KIND_CONTEXT || context->adapter!=adapter)return STATUS_INVALID_PARAMETER;
    UINT start=args->DmaBufferPrivateDataSubmissionStartOffset;
    UINT end=args->DmaBufferPrivateDataSubmissionEndOffset;
#if defined(QLG_WDDM2)
    /* Virtual packets may describe the UMD prefix without legacy offsets. */
    if(!start && !end && args->DmaBufferUmdPrivateDataSize==sizeof(QLV_NATIVE_COMMAND))
        end=sizeof(QLV_NATIVE_COMMAND);
#endif
    if(!start && !end && !args->DmaBufferSize)return STATUS_SUCCESS;
    if(!args->pDmaBufferPrivateData || end<start || end-start!=sizeof(QLV_NATIVE_COMMAND) ||
       end>args->DmaBufferPrivateDataSize)return STATUS_INVALID_PARAMETER;
    QLV_NATIVE_COMMAND command;
    RtlCopyMemory(&command,(const UCHAR*)args->pDmaBufferPrivateData+start,sizeof(command));
    if(command.magic!=QLV_NATIVE_COMMAND_MAGIC || command.version!=QLV_NATIVE_JOB_VERSION ||
       command.bytes!=sizeof(command) || !command.job || command.reserved)return STATUS_INVALID_PARAMETER;
    if(!adapter->venus_native_job_cancel)return STATUS_NOT_SUPPORTED;
    return adapter->venus_native_job_cancel(adapter->services.context,context->native_queue_token,command.job);
}

NTSTATUS APIENTRY QlgQueryCurrentFence(HANDLE handle, DXGKARG_QUERYCURRENTFENCE *args)
{
    QLG_ADAPTER *adapter = handle;
    KIRQL level;

    if (args->NodeOrdinal != QLG_RENDER_NODE || args->EngineOrdinal != QLG_RENDER_ENGINE)
        return STATUS_INVALID_PARAMETER;
    level = adapter->services.lock(adapter->services.context);
    args->CurrentFence = adapter->engine ? QlgEngineFenceLocked(adapter->engine) : 0;
    adapter->services.unlock(adapter->services.context, level);
    return STATUS_SUCCESS;
}

NTSTATUS APIENTRY QlgResetFromTimeout(HANDLE handle)
{
    QLG_ADAPTER *adapter = handle;
    NTSTATUS status;
    KIRQL level;
    level = adapter->services.lock(adapter->services.context);
    qlg_reset_begin(adapter->state);
    if (adapter->engine)
        QlgEngineCloseLocked(adapter->engine);
    adapter->services.unlock(adapter->services.context, level);
    // Never wait for hardware or a worker while holding the DISPATCH-level lock.
    // Failure leaves all references pinned; pretending quiescence risks DMA UAF.
    // An adapter without an attached engine has never executed any work.
    if (adapter->engine) {
        if (!QlgEngineQuiesce(adapter->engine))
            return STATUS_IO_TIMEOUT;
        status = QlgEngineCancelQuiesced(adapter->engine);

        if (!NT_SUCCESS(status))
            return status;
    }
    status = QlgResetMemory(adapter);

    if (!NT_SUCCESS(status))
        return status;
    level = adapter->services.lock(adapter->services.context);
    status = qlg_reset_quiesced(adapter->state);
    adapter->services.unlock(adapter->services.context, level);
    return status;
}

NTSTATUS APIENTRY QlgRestartFromTimeout(HANDLE handle)
{
    QLG_ADAPTER *adapter = handle;
    NTSTATUS status;
    KIRQL level = adapter->services.lock(adapter->services.context);
    status = qlg_restart_ready(adapter->state);

    if (NT_SUCCESS(status) && adapter->engine)
        status = QlgEngineRestartReadyLocked(adapter->engine);
    adapter->services.unlock(adapter->services.context, level);
    if (!NT_SUCCESS(status))
        return status;

    if (adapter->engine) {
        status = QlgEngineRestartWorker(adapter->engine);

        if (!NT_SUCCESS(status))
            return status;
    }
    level = adapter->services.lock(adapter->services.context);
    status = qlg_restart(adapter->state);

    if (NT_SUCCESS(status) && adapter->engine)
        QlgEngineRestartLocked(adapter->engine);
    adapter->services.unlock(adapter->services.context, level);
    return status;
}
