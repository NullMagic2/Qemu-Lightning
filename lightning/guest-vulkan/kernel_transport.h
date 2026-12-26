/* Module: lightning.guest_vulkan.kernel_transport
 * Purpose: Define owned native Venus adapter/device lifetime hooks.
 * Created: 2026-10-09
 * Architecture: Miniport Start/Stop and validated Device/Escape hooks call this
 * WDK boundary. Rust validates packets; the host owns genuine Vulkan resources.
 */
#pragma once
#include <ntddk.h>
#include <dispmprt.h>
#include "native_context.h"
#include "native_job.h"

NTSTATUS QlvKernelCreate(const DXGKRNL_INTERFACE *kernel, const CM_RESOURCE_LIST *resources,
                         void **output);
NTSTATUS QlvKernelDestroy(void *transport);
/* Check the supervised worker generation at D0 without resetting live DMA.
 * The first new OPEN performs the existing bounded, revocation-safe recovery. */
NTSTATUS QlvKernelObserveResume(void *transport);
NTSTATUS QlvKernelDeviceClose(void *transport, void *device_owner);
/* Allocation leases belong to the adapter, independently of any user device.
 * Release consumes the token; a failed host release remains in the bounded
 * transport table for retry/teardown. Call only at PASSIVE_LEVEL. */
NTSTATUS QlvKernelQueryBlobBudget(void *transport, UINT64 *budget, UINT64 *usage, UINT64 *aperture);
NTSTATUS QlvKernelRetainAllocation(void *transport, ULONG shared_id, UINT64 *lease);
void QlvKernelReleaseAllocation(void *transport, UINT64 lease);
/* Register the exact retained native blob without borrowing a user ICD device. */
NTSTATUS QlvKernelRegisterAllocationScanout(void *transport, UINT64 lease, void *packet);
/* Native context owners retain only a token. Old tokens stay harmless after
 * transport replacement; live session identity is checked again at execution.
 * Bind and release run at PASSIVE_LEVEL, outside the display adapter spinlock. */
NTSTATUS QlvKernelNativeQueueBind(void *transport, const QLV_NATIVE_CONTEXT *binding,
                                  UINT64 *token);
NTSTATUS QlvKernelNativeQueueRelease(void *transport, UINT64 token);
/* PASSIVE-only native scheduler boundary. Claim transfers a staged job to the
 * engine; requeue returns an unexecuted job after DMA-boundary preemption.
 * Run returns success only after the real renderer GPU timeline completes.
 * Abort refuses to release an attempted job without that completion proof. */
/* Cancel an OS software-queued ticket without submitting GPU work. Idempotent
 * after prior cancellation/context release; claimed engine jobs remain owned. */
NTSTATUS QlvKernelNativeJobCancel(void *transport,UINT64 queue,UINT64 token);
NTSTATUS QlvKernelNativeJobClaim(void *transport,UINT64 queue,UINT64 token,void **job);
NTSTATUS QlvKernelNativeJobRequeue(void *transport,void *job);
NTSTATUS QlvKernelNativeJobRun(void *transport,void *job);
NTSTATUS QlvKernelNativeJobRetire(void *transport,void *job);
NTSTATUS QlvKernelEscape(void *transport, void *device_owner, const DXGKARG_ESCAPE *args);
/* The miniport publishes ISR admission before Enable. Disable runs under
 * Dxgkrnl interrupt synchronization; then flush DPCs and call Dpc once to wake
 * a retained exchange before destroying storage. No ISR rundown call is legal. */
NTSTATUS QlvKernelEnableInterrupts(void *transport);
void QlvKernelDisableInterrupts(void *transport);
BOOLEAN QlvKernelInterrupt(void *transport);
void QlvKernelDpc(void *transport);
/* Any IRQL up to DIRQL; offset must lie inside the mapped control BAR. */
void QlvKernelWriteRegister(void *transport, ULONG offset, ULONG value);
ULONG QlvKernelReadRegister(void *transport, ULONG offset);
