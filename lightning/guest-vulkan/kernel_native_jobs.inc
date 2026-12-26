/* Included by kernel_transport.c: shares its mailbox mutex and rundown.
 * Job payloads are immutable kernel copies. A scheduler claim owns the copied
 * process/session generation independently of the context's registry slot.
 * Ordinary protocol calls remain available between GPU-completion polls. */
C_ASSERT(sizeof(QLV_NATIVE_JOB_PACKET)==64);
C_ASSERT(sizeof(QLV_NATIVE_COMMAND)==32);

static UINT64 native_next_token(void)
{
    LONG64 previous=InterlockedCompareExchange64(&next_native_queue_token,0,0);
    for(;;){
        if(previous==MAXLONGLONG)return 0;
        LONG64 observed=InterlockedCompareExchange64(&next_native_queue_token,previous+1,previous);
        if(observed==previous)return (UINT64)previous+1;
        previous=observed;
    }
}
static QLV_KERNEL_CLIENT *native_client(QLV_KERNEL_ADAPTER *adapter,
                                        UINT64 session,PEPROCESS process,ULONG generation)
{
    if(adapter->closing || adapter->lost || adapter->generation!=generation)return NULL;
    for(SIZE_T i=0;i<QLV_KERNEL_MAX_CLIENTS;++i){
        QLV_KERNEL_CLIENT *client=&adapter->clients[i];
        if(client->context==session && client->process==process && client->generation==generation)
            return client;
    }
    return NULL;
}
static QLV_KERNEL_NATIVE_QUEUE *native_queue(QLV_KERNEL_ADAPTER *adapter,UINT64 token)
{
    for(LIST_ENTRY *e=adapter->native_queues.Flink;e!=&adapter->native_queues;e=e->Flink){
        QLV_KERNEL_NATIVE_QUEUE *queue=CONTAINING_RECORD(e,QLV_KERNEL_NATIVE_QUEUE,link);
        if(queue->token==token)return queue;
    }
    return NULL;
}
static void native_free_job(QLV_KERNEL_ADAPTER *adapter,QLV_KERNEL_NATIVE_JOB *job)
{
    if(job->claimed)--adapter->native_claimed_count;
    else RemoveEntryList(&job->link);
    RemoveEntryList(&job->all_link);
    --adapter->native_job_count;
    ObDereferenceObject(job->process);
    ExFreePoolWithTag(job,(ULONG)QLV_KERNEL_POOL_TAG);
}
static void native_discard_staged(QLV_KERNEL_ADAPTER *adapter,QLV_KERNEL_NATIVE_QUEUE *queue)
{
    while(!IsListEmpty(&queue->jobs))
        native_free_job(adapter,CONTAINING_RECORD(queue->jobs.Flink,QLV_KERNEL_NATIVE_JOB,link));
}
/* Completion counters are kernel owned. User protocol traffic must never
 * signal or destroy one, including via an ordinary submission's sync prefix. */
static BOOLEAN native_sync_owned(QLV_KERNEL_ADAPTER *adapter,UINT64 session,UINT64 sync)
{
    for(LIST_ENTRY *e=adapter->native_jobs.Flink;e!=&adapter->native_jobs;e=e->Flink){
        QLV_KERNEL_NATIVE_JOB *job=CONTAINING_RECORD(e,QLV_KERNEL_NATIVE_JOB,all_link);
        if(job->session==session && job->generation==adapter->generation && job->completion_sync==sync)
            return TRUE;
    }
    return FALSE;
}
static BOOLEAN native_sync_mutation(QLV_KERNEL_ADAPTER *adapter,const QLV_HEADER *request,
                                     const void *payload)
{
    if(request->operation==QLV_WRITE_SYNC || request->operation==QLV_DESTROY_SYNC)
        return native_sync_owned(adapter,request->context,request->resource);
    if(request->operation==QLV_SUBMIT){
        const QLV_SYNC_POINT *points=payload;
        for(UINT64 i=0;i<request->offset;++i)
            if(native_sync_owned(adapter,request->context,points[i].sync))return TRUE;
    }
    return FALSE;
}
static NTSTATUS native_job_escape(QLV_KERNEL_ADAPTER *adapter,void *device,
                                   const DXGKARG_ESCAPE *args,const void *snapshot)
{
    const QLV_NATIVE_JOB_PACKET *packet=snapshot;
    const SIZE_T payload=(SIZE_T)packet->sync_count*sizeof(QLV_SYNC_POINT)+packet->command_bytes;
    QLV_KERNEL_NATIVE_QUEUE *queue=NULL;
    QLV_KERNEL_NATIVE_JOB *created=NULL;
    NTSTATUS status;
    if(packet->version!=QLV_NATIVE_JOB_VERSION || packet->bytes!=sizeof(*packet) ||
       packet->reserved || !packet->session || !packet->queue_key ||
       packet->sync_count>QLV_MAX_SUBMIT_SYNCS || payload>QLV_MAX_PAYLOAD_BYTES ||
       args->PrivateDriverDataSize!=sizeof(*packet)+payload ||
       (packet->operation==QLV_NATIVE_JOB_STAGE ?
          (!packet->command_bytes || packet->command_bytes%sizeof(ULONG) || packet->job ||
           packet->ring_index>=QLV_MAX_TIMELINES) :
        packet->operation==QLV_NATIVE_JOB_CANCEL ?
          (!packet->job || payload || packet->ring_index) : TRUE))
        return STATUS_INVALID_PARAMETER;
    status=enter(adapter);
    if(!NT_SUCCESS(status))return status;
    observe_worker_loss(adapter);
    for(LIST_ENTRY *e=adapter->native_queues.Flink;e!=&adapter->native_queues;e=e->Flink){
        QLV_KERNEL_NATIVE_QUEUE *candidate=CONTAINING_RECORD(e,QLV_KERNEL_NATIVE_QUEUE,link);
        if(candidate->session==packet->session && candidate->queue_key==packet->queue_key &&
           candidate->process==PsGetCurrentProcess()){
            queue=candidate;break;
        }
    }
    if(!queue){status=STATUS_ACCESS_DENIED;goto done;}
    QLV_KERNEL_CLIENT *client=native_client(adapter,queue->session,queue->process,queue->generation);
    if(!client){status=STATUS_DEVICE_REMOVED;goto done;}
    if(client->device!=device){status=STATUS_ACCESS_DENIED;goto done;}
    if(packet->operation==QLV_NATIVE_JOB_CANCEL){
        status=STATUS_NOT_FOUND;
        for(LIST_ENTRY *e=queue->jobs.Flink;e!=&queue->jobs;e=e->Flink){
            QLV_KERNEL_NATIVE_JOB *job=CONTAINING_RECORD(e,QLV_KERNEL_NATIVE_JOB,link);
            if(job->token==packet->job){native_free_job(adapter,job);status=STATUS_SUCCESS;break;}
        }
        goto done;
    }
    const QLV_SYNC_POINT *points=(const void*)(packet+1);
    for(UINT i=0;i<packet->sync_count;++i)
        if(!points[i].sync || native_sync_owned(adapter,packet->session,points[i].sync)){
            status=STATUS_ACCESS_DENIED;goto done;
        }
    if(adapter->native_job_count==QLV_NATIVE_JOB_SLOTS){status=STATUS_DEVICE_BUSY;goto done;}
    created=ExAllocatePool2(POOL_FLAG_NON_PAGED,sizeof(*created)+payload,(ULONG)QLV_KERNEL_POOL_TAG);
    if(!created){status=STATUS_INSUFFICIENT_RESOURCES;goto done;}
    created->token=native_next_token();
    if(!created->token){
        ExFreePoolWithTag(created,(ULONG)QLV_KERNEL_POOL_TAG);created=NULL;
        status=STATUS_INSUFFICIENT_RESOURCES;goto done;
    }
    created->queue_token=queue->token;created->session=queue->session;
    created->generation=queue->generation;created->process=queue->process;
    created->packet=*packet;
    RtlCopyMemory(created->payload,packet+1,payload);
    ObReferenceObject(created->process);
    InsertTailList(&queue->jobs,&created->link);
    InsertTailList(&adapter->native_jobs,&created->all_link);
    ++adapter->native_job_count;
    QLV_NATIVE_JOB_PACKET reply=*packet;reply.job=created->token;
    __try {RtlCopyMemory(args->pPrivateDriverData,&reply,sizeof(reply));status=STATUS_SUCCESS;}
    __except(EXCEPTION_EXECUTE_HANDLER){status=GetExceptionCode();native_free_job(adapter,created);}
done:
    leave(adapter);return status;
}
/* Dxgkrnl cancels software-queued packets after device loss. Their immutable
 * payload already exists,but it has not been claimed by the hardware worker.
 * This cleanup uses only the kernel context token,not the current process or a
 * live renderer session. It must remain possible after transport loss. */
NTSTATUS QlvKernelNativeJobCancel(void *transport,UINT64 context,UINT64 token)
{
    QLV_KERNEL_ADAPTER *adapter=transport;
    if(!context || !token || KeGetCurrentIrql()!=PASSIVE_LEVEL)return STATUS_INVALID_PARAMETER;
    if(!adapter)return STATUS_SUCCESS; /* Stop already discarded staged jobs. */
    if(!ExAcquireRundownProtection(&adapter->rundown))return STATUS_DEVICE_NOT_READY;
    NTSTATUS status=enter(adapter);
    if(status==STATUS_SUCCESS){
        for(LIST_ENTRY *e=adapter->native_jobs.Flink;e!=&adapter->native_jobs;e=e->Flink){
            QLV_KERNEL_NATIVE_JOB *job=CONTAINING_RECORD(e,QLV_KERNEL_NATIVE_JOB,all_link);
            if(job->token!=token)continue;
            if(job->queue_token!=context)status=STATUS_ACCESS_DENIED;
            else if(job->claimed)status=STATUS_DEVICE_BUSY;
            else native_free_job(adapter,job);
            break;
        }
        leave(adapter);
    }
    ExReleaseRundownProtection(&adapter->rundown);return status;
}
NTSTATUS QlvKernelNativeJobClaim(void *transport,UINT64 context,UINT64 token,void **output)
{
    QLV_KERNEL_ADAPTER *adapter=transport;
    if(!adapter || !context || !token || !output || KeGetCurrentIrql()!=PASSIVE_LEVEL)
        return STATUS_INVALID_PARAMETER;
    if(!ExAcquireRundownProtection(&adapter->rundown))return STATUS_DEVICE_NOT_READY;
    NTSTATUS status=enter(adapter);
    if(!NT_SUCCESS(status))goto done;
    observe_worker_loss(adapter);
    QLV_KERNEL_NATIVE_QUEUE *queue=native_queue(adapter,context);
    if(!queue || !native_client(adapter,queue->session,queue->process,queue->generation)){
        status=STATUS_DEVICE_REMOVED;goto unlocked;
    }
    status=STATUS_NOT_FOUND;
    for(LIST_ENTRY *e=queue->jobs.Flink;e!=&queue->jobs;e=e->Flink){
        QLV_KERNEL_NATIVE_JOB *job=CONTAINING_RECORD(e,QLV_KERNEL_NATIVE_JOB,link);
        if(job->token==token){
            RemoveEntryList(e);job->claimed=TRUE;++adapter->native_claimed_count;
            *output=job;status=STATUS_SUCCESS;break;
        }
    }
unlocked:
    leave(adapter);
done:
    ExReleaseRundownProtection(&adapter->rundown);return status;
}
NTSTATUS QlvKernelNativeJobRequeue(void *transport,void *owner)
{
    QLV_KERNEL_ADAPTER *adapter=transport;QLV_KERNEL_NATIVE_JOB *job=owner;
    if(!adapter || !job || !job->claimed || job->attempted || KeGetCurrentIrql()!=PASSIVE_LEVEL)
        return STATUS_INVALID_PARAMETER;
    if(!ExAcquireRundownProtection(&adapter->rundown))return STATUS_DEVICE_NOT_READY;
    NTSTATUS status=enter(adapter);
    if(NT_SUCCESS(status)){
        observe_worker_loss(adapter);
        QLV_KERNEL_NATIVE_QUEUE *queue=native_queue(adapter,job->queue_token);
        if(!queue || !native_client(adapter,job->session,job->process,job->generation))status=STATUS_DEVICE_REMOVED;
        else {
            InsertTailList(&queue->jobs,&job->link);job->claimed=FALSE;
            --adapter->native_claimed_count;status=STATUS_SUCCESS;
        }
        leave(adapter);
    }
    ExReleaseRundownProtection(&adapter->rundown);return status;
}
static NTSTATUS native_exchange(QLV_KERNEL_ADAPTER *adapter,QLV_KERNEL_NATIVE_JOB *job,
                                 QLV_HEADER *request,const void *payload,QLV_HEADER *reply)
{
    observe_worker_loss(adapter);
    if(!native_client(adapter,job->session,job->process,job->generation))return STATUS_DEVICE_REMOVED;
    request->magic=(ULONG)QLV_MAGIC;request->version=(USHORT)QLV_VERSION;request->context=job->session;
    NTSTATUS status=exchange(adapter,request,payload,reply,NULL,(ULONG)QLV_HEADER_BYTES);
    if(!NT_SUCCESS(status))return status;
    return reply->status==QLV_STATUS_SUCCESS ? STATUS_SUCCESS : STATUS_DEVICE_REMOVED;
}
/* Retry only the terminal fence,never an attempted command stream. The same
 * retained session,generation and GPU ring must acknowledge the new fence. */
static NTSTATUS native_send_fence(QLV_KERNEL_ADAPTER *adapter,QLV_KERNEL_NATIVE_JOB *job)
{
    if(job->fence_sent)return STATUS_SUCCESS;
    QLV_SYNC_POINT point={job->completion_sync,1};
    QLV_HEADER request={0},reply;
    request.operation=(USHORT)QLV_SUBMIT;
    request.value=job->packet.ring_index;request.offset=1;request.payload_bytes=sizeof(point);
    NTSTATUS status=native_exchange(adapter,job,&request,&point,&reply);
    if(status==STATUS_SUCCESS)job->fence_sent=TRUE;
    return status;
}
static NTSTATUS native_wait_gpu(QLV_KERNEL_ADAPTER *adapter,QLV_KERNEL_NATIVE_JOB *job)
{
    if(job->complete)return STATUS_SUCCESS;
    if(!job->fence_sent)return STATUS_DEVICE_BUSY;
    const UINT64 start=KeQueryInterruptTime();
    for(;;){
        QLV_HEADER request={0},reply;
        NTSTATUS status=enter(adapter);
        if(!NT_SUCCESS(status))return status;
        request.operation=(USHORT)QLV_READ_SYNC;request.resource=job->completion_sync;
        status=native_exchange(adapter,job,&request,NULL,&reply);
        if(status==STATUS_SUCCESS && reply.value>=1)job->complete=TRUE;
        leave(adapter);
        if(status!=STATUS_SUCCESS || job->complete)return status;
        /* The worker is bounded by the graphics timeout. No lock is held while
         * waiting, so CPU signal operations on other queues can make progress. */
        if(KeQueryInterruptTime()-start>=UINT64_C(20000000))return STATUS_IO_TIMEOUT;
        LARGE_INTEGER delay;delay.QuadPart=-10000;
        status=KeDelayExecutionThread(KernelMode,FALSE,&delay);
        if(status!=STATUS_SUCCESS)return status;
    }
}
NTSTATUS QlvKernelNativeJobRun(void *transport,void *owner)
{
    QLV_KERNEL_ADAPTER *adapter=transport;QLV_KERNEL_NATIVE_JOB *job=owner;
    if(!adapter || !job || !job->claimed || KeGetCurrentIrql()!=PASSIVE_LEVEL)
        return STATUS_INVALID_PARAMETER;
    if(!ExAcquireRundownProtection(&adapter->rundown))return STATUS_DEVICE_NOT_READY;
    NTSTATUS status=enter(adapter);
    if(!NT_SUCCESS(status))goto done;
    if(!job->attempted){
        QLV_HEADER request={0},reply;
        request.operation=(USHORT)QLV_CREATE_SYNC;
        status=native_exchange(adapter,job,&request,NULL,&reply);
        if(status!=STATUS_SUCCESS)goto unlocked;
        if(!reply.resource){status=STATUS_DEVICE_PROTOCOL_ERROR;goto unlocked;}
        job->completion_sync=reply.resource;
        RtlZeroMemory(&request,sizeof(request));request.operation=(USHORT)QLV_SUBMIT;
        request.value=job->packet.ring_index;request.bytes=job->packet.command_bytes;
        request.offset=job->packet.sync_count;
        request.payload_bytes=(ULONG)(request.bytes+request.offset*sizeof(QLV_SYNC_POINT));
        const QLV_SYNC_POINT *points=(const void*)job->payload;
        for(UINT i=0;i<job->packet.sync_count;++i)
            if(native_sync_owned(adapter,job->session,points[i].sync)){
                status=STATUS_ACCESS_DENIED;goto unlocked;
            }
        /* Once attempted, no error or notification retry may replay commands. */
        job->attempted=TRUE;
        status=native_exchange(adapter,job,&request,job->payload,&reply);
        if(status!=STATUS_SUCCESS)goto unlocked;
    }
    /* A full64-point user payload needs no spare slot. A retry reaches only
     * this independent fence on the original queue,not the commands above. */
    status=native_send_fence(adapter,job);
unlocked:
    leave(adapter);
    if(status==STATUS_SUCCESS)status=native_wait_gpu(adapter,job);
done:
    ExReleaseRundownProtection(&adapter->rundown);return status;
}
NTSTATUS QlvKernelNativeJobRetire(void *transport,void *owner)
{
    QLV_KERNEL_ADAPTER *adapter=transport;QLV_KERNEL_NATIVE_JOB *job=owner;
    if(!adapter || !job || !job->claimed || KeGetCurrentIrql()!=PASSIVE_LEVEL)
        return STATUS_INVALID_PARAMETER;
    if(!ExAcquireRundownProtection(&adapter->rundown))return STATUS_DEVICE_NOT_READY;
    NTSTATUS status=STATUS_SUCCESS;
    if(job->attempted && !job->complete){
        if(!job->fence_sent){
            status=enter(adapter);
            if(status!=STATUS_SUCCESS)goto done;
            status=native_send_fence(adapter,job);
            leave(adapter);
        }
        if(status==STATUS_SUCCESS)status=native_wait_gpu(adapter,job);
    }
    if(status!=STATUS_SUCCESS)goto done;
    status=enter(adapter);
    if(status!=STATUS_SUCCESS)goto done;
    if(job->completion_sync && native_client(adapter,job->session,job->process,job->generation)){
        QLV_HEADER request={0},reply;
        request.operation=(USHORT)QLV_DESTROY_SYNC;request.resource=job->completion_sync;
        status=native_exchange(adapter,job,&request,NULL,&reply);
    }
    if(status==STATUS_SUCCESS)native_free_job(adapter,job);
    leave(adapter);
done:
    ExReleaseRundownProtection(&adapter->rundown);return status;
}
