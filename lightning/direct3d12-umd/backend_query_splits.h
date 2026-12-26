/* Logical query intervals share physical segments of each Vulkan query type.
 * EndQuery reduces its interval on the GPU. Internal compute work is outside
 * every statistics interval, including when another logical query stays open. */
#pragma once
#include "backend_query.h"
#include "backend_query_sum_code.h"
#define QUERY_LANES 6
#define QUERY_NONE UINT32_MAX
struct query_lane {
    VkQueryPool pool;
    UINT capacity,active,next,current,stride;
    uintptr_t owner;VkBuffer results;VkDeviceAddress address;
};
struct query_split_event {
    UINT close_mask,open_mask,close_index[QUERY_LANES],open_index[QUERY_LANES];
    UINT first,segments,lane;
};
struct query_split_batch {
    VkDevice device;PFN_vkGetDeviceProcAddr get;UINT count;
    VkPipelineLayout layout;VkPipeline pipeline;
    struct query_split_event *events;
    struct query_lane lanes[QUERY_LANES];
    PFN_vkCmdPushConstants push;
    PFN_vkCmdResetQueryPool reset;
    PFN_vkCmdBeginQuery begin;PFN_vkCmdEndQuery end;
    PFN_vkCmdBeginQueryIndexedEXT begin_indexed;PFN_vkCmdEndQueryIndexedEXT end_indexed;
    PFN_vkCmdCopyQueryPoolResults copy;
};
static BOOL query_split_helper(const QLDX12_GRAPHICS_STEP *s){return (s->work.kind==QLDX12_NC_PREDICATE_SET&&s->predicate_source)||predicate_buffer_step(s)||predicate_texture_step(s)||predicate_image_step(s);}
static UINT query_lane_index(const QLDX12_NC_QUERY_WORK *q){return q->heap_kind==0?0:q->heap_kind==2?1:2+q->data_kind-4;}
static BOOL query_virtual_required(UINT count,const QLDX12_GRAPHICS_STEP *steps){
 for(UINT i=0;i<count;++i)if(steps[i].query_cache&&(steps[i].work.kind==QLDX12_NC_QUERY_BEGIN||steps[i].work.kind==QLDX12_NC_QUERY_END))return TRUE;
 return FALSE;
}
static void query_splits_destroy(struct predicate_batch *b){
 struct query_split_batch *q=b->query_splits;if(!q)return;
 if(q->pipeline)((PFN_vkDestroyPipeline)(uintptr_t)q->get(q->device,"vkDestroyPipeline"))(q->device,q->pipeline,NULL);
 if(q->layout)((PFN_vkDestroyPipelineLayout)(uintptr_t)q->get(q->device,"vkDestroyPipelineLayout"))(q->device,q->layout,NULL);
 for(UINT k=0;k<QUERY_LANES;++k){if(q->lanes[k].pool)((PFN_vkDestroyQueryPool)(uintptr_t)q->get(q->device,"vkDestroyQueryPool"))(q->device,q->lanes[k].pool,NULL);if(q->lanes[k].owner)ql_dx12_buffer_destroy(q->lanes[k].owner);}
 HeapFree(GetProcessHeap(),0,q->events);HeapFree(GetProcessHeap(),0,q);b->query_splits=NULL;
}
static HRESULT query_splits_prepare(struct predicate_batch *b,UINT count,const QLDX12_GRAPHICS_STEP *steps){
 if(!query_virtual_required(count,steps))return S_OK;
 if((SIZE_T)count>SIZE_MAX/sizeof(struct query_split_event)||(SIZE_T)count>SIZE_MAX/sizeof(UINT))return E_OUTOFMEMORY;
 struct query_split_batch *q=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,sizeof(*q));if(!q)return E_OUTOFMEMORY;
 b->query_splits=q;q->device=b->device;q->get=b->get;q->count=count;
 q->events=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,(SIZE_T)count*sizeof(*q->events));
 UINT *links=HeapAlloc(GetProcessHeap(),0,(SIZE_T)count*sizeof(*links));
 if(!q->events||!links){HeapFree(GetProcessHeap(),0,links);return E_OUTOFMEMORY;}
 HRESULT status=E_INVALIDARG;VkShaderModule module=VK_NULL_HANDLE;UINT head=QUERY_NONE;
 for(UINT i=0;i<count;++i){const QLDX12_GRAPHICS_STEP *s=&steps[i];struct query_split_event *event=&q->events[i];UINT kind=s->work.kind;
  if(kind==QLDX12_NC_QUERY_BEGIN||kind==QLDX12_NC_QUERY_END){
   UINT k=query_lane_index(&s->work.query);if(k>=QUERY_LANES||!s->query_cache||!s->query_cache_address||!s->cbvs.create_scratch)goto done;
   event->lane=k;struct query_lane *lane=&q->lanes[k];
   if(lane->active)event->close_mask|=1u<<k;
   if(kind==QLDX12_NC_QUERY_BEGIN){
    for(UINT at=head;at!=QUERY_NONE;at=links[at])if(steps[at].query_owner==s->query_owner&&steps[at].work.query.index==s->work.query.index)goto done;
    links[i]=head;head=i;++lane->active;event->first=lane->next;
   }else{
    UINT *link=&head;while(*link!=QUERY_NONE){const QLDX12_GRAPHICS_STEP *begin=&steps[*link];if(begin->query_owner==s->query_owner&&begin->work.query.index==s->work.query.index&&begin->work.query.data_kind==s->work.query.data_kind)break;link=&links[*link];}
    if(*link==QUERY_NONE||!lane->active)goto done;
    UINT begin=*link;*link=links[begin];--lane->active;event->first=q->events[begin].first;
    if(q->lanes[1].active)event->close_mask|=2u;
    event->segments=lane->next-event->first;
   }
   if(lane->active)event->open_mask|=1u<<k;
   if(kind==QLDX12_NC_QUERY_END&&q->lanes[1].active)event->open_mask|=2u;
  }else if(ms_tile_step(s)||predicate_multisample_step(s)||kind==QLDX12_NC_IMAGE_BLIT){for(UINT k=0;k<QUERY_LANES;++k)if(q->lanes[k].active){event->close_mask|=1u<<k;event->open_mask|=1u<<k;}}else if(query_split_helper(s)&&q->lanes[1].active){event->close_mask=event->open_mask=2u;}
  for(UINT k=0;k<QUERY_LANES;++k){struct query_lane *lane=&q->lanes[k];if(event->close_mask&(1u<<k))event->close_index[k]=lane->current;if(event->open_mask&(1u<<k)){if(lane->next==UINT32_MAX){status=E_OUTOFMEMORY;goto done;}event->open_index[k]=lane->current=lane->next++;}}
 }
 if(head!=QUERY_NONE)goto done;
 status=E_NOINTERFACE;
#define QGET(type,name) type name=(type)(uintptr_t)b->get(b->device,#name);if(!name)goto done
 QGET(PFN_vkCreateQueryPool,vkCreateQueryPool);QGET(PFN_vkDestroyQueryPool,vkDestroyQueryPool);
 QGET(PFN_vkCreatePipelineLayout,vkCreatePipelineLayout);QGET(PFN_vkDestroyPipelineLayout,vkDestroyPipelineLayout);
 QGET(PFN_vkCreateShaderModule,vkCreateShaderModule);QGET(PFN_vkDestroyShaderModule,vkDestroyShaderModule);
 QGET(PFN_vkCreateComputePipelines,vkCreateComputePipelines);QGET(PFN_vkDestroyPipeline,vkDestroyPipeline);
 QGET(PFN_vkGetBufferDeviceAddress,vkGetBufferDeviceAddress);
#undef QGET
#define QCMD(field,type,name) q->field=(type)(uintptr_t)b->get(b->device,name);if(!q->field)goto done
 QCMD(push,PFN_vkCmdPushConstants,"vkCmdPushConstants");QCMD(reset,PFN_vkCmdResetQueryPool,"vkCmdResetQueryPool");QCMD(begin,PFN_vkCmdBeginQuery,"vkCmdBeginQuery");QCMD(end,PFN_vkCmdEndQuery,"vkCmdEndQuery");QCMD(copy,PFN_vkCmdCopyQueryPoolResults,"vkCmdCopyQueryPoolResults");
 if(q->lanes[3].next||q->lanes[4].next||q->lanes[5].next){QCMD(begin_indexed,PFN_vkCmdBeginQueryIndexedEXT,"vkCmdBeginQueryIndexedEXT");QCMD(end_indexed,PFN_vkCmdEndQueryIndexedEXT,"vkCmdEndQueryIndexedEXT");}
#undef QCMD
#define QVK(call) do{VkResult result=(call);if(result!=VK_SUCCESS){status=result==VK_ERROR_DEVICE_LOST?DXGI_ERROR_DEVICE_REMOVED:result==VK_ERROR_OUT_OF_HOST_MEMORY||result==VK_ERROR_OUT_OF_DEVICE_MEMORY?E_OUTOFMEMORY:E_FAIL;goto done;}}while(0)
 for(UINT k=0;k<QUERY_LANES;++k){struct query_lane *lane=&q->lanes[k];if(!lane->next)continue;
  UINT kind=k==0?0:k==1?2:3;lane->capacity=lane->next;lane->stride=ql_dx12_query_stride(kind);
  if(lane->capacity>UINT32_MAX/(lane->stride/4)){status=E_OUTOFMEMORY;goto done;}
  VkQueryPoolCreateInfo pool={.sType=VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO,.queryType=k==0?VK_QUERY_TYPE_OCCLUSION:k==1?VK_QUERY_TYPE_PIPELINE_STATISTICS:VK_QUERY_TYPE_TRANSFORM_FEEDBACK_STREAM_EXT,.queryCount=lane->capacity,.pipelineStatistics=k==1?QLDX12_QUERY_STATISTICS_MASK:0};QVK(vkCreateQueryPool(b->device,&pool,NULL,&lane->pool));
  const QLDX12_GRAPHICS_STEP *source=NULL;for(UINT i=0;i<count;++i)if(steps[i].work.kind==QLDX12_NC_QUERY_BEGIN&&query_lane_index(&steps[i].work.query)==k){source=&steps[i];break;}
  if(!source){status=E_INVALIDARG;goto done;}
  status=source->cbvs.create_scratch(source->cbvs.scratch_context,(uint64_t)lane->capacity*lane->stride,&lane->owner,&lane->results);if(FAILED(status))goto done;
  VkBufferDeviceAddressInfo info={.sType=VK_STRUCTURE_TYPE_BUFFER_DEVICE_ADDRESS_INFO,.buffer=lane->results};lane->address=vkGetBufferDeviceAddress(b->device,&info);if(!lane->address){status=E_FAIL;goto done;}
 }
 VkPushConstantRange range={VK_SHADER_STAGE_COMPUTE_BIT,0,32};VkPipelineLayoutCreateInfo layout={.sType=VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,.pushConstantRangeCount=1,.pPushConstantRanges=&range};QVK(vkCreatePipelineLayout(b->device,&layout,NULL,&q->layout));
 VkShaderModuleCreateInfo shader={.sType=VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,.codeSize=sizeof(query_sum_code),.pCode=query_sum_code};QVK(vkCreateShaderModule(b->device,&shader,NULL,&module));
 VkComputePipelineCreateInfo pipeline={.sType=VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO,.stage={.sType=VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,.stage=VK_SHADER_STAGE_COMPUTE_BIT,.module=module,.pName="main"},.layout=q->layout};QVK(vkCreateComputePipelines(b->device,VK_NULL_HANDLE,1,&pipeline,NULL,&q->pipeline));
 status=S_OK;
done:
 HeapFree(GetProcessHeap(),0,links);if(module)((PFN_vkDestroyShaderModule)(uintptr_t)b->get(b->device,"vkDestroyShaderModule"))(b->device,module,NULL);return status;
#undef QVK
}
static void query_virtual_barrier(struct predicate_batch *b,VkCommandBuffer command,VkPipelineStageFlags2 destination,VkAccessFlags2 access){
 VkMemoryBarrier2 memory={.sType=VK_STRUCTURE_TYPE_MEMORY_BARRIER_2,.srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,.srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT,.dstStageMask=destination,.dstAccessMask=access};VkDependencyInfo dependency={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.memoryBarrierCount=1,.pMemoryBarriers=&memory};b->barrier(command,&dependency);
}
static void query_physical_begin(struct query_split_batch *q,VkCommandBuffer command,UINT k,VkQueryPool pool,UINT index){if(k>2)q->begin_indexed(command,pool,index,0,k-2);else q->begin(command,pool,index,k==0?VK_QUERY_CONTROL_PRECISE_BIT:0);}
static void query_physical_end(struct query_split_batch *q,VkCommandBuffer command,UINT k,VkQueryPool pool,UINT index){if(k>2)q->end_indexed(command,pool,index,k-2);else q->end(command,pool,index);}
static void query_split_before(struct predicate_batch *b,VkCommandBuffer command,UINT i,PFN_vkCmdEndQuery unused){
 (void)unused;if(!b||!b->query_splits)return;struct query_split_batch *q=b->query_splits;const struct query_split_event *e=&q->events[i];
 for(UINT k=0;k<QUERY_LANES;++k)if(e->close_mask&(1u<<k)){struct query_lane *lane=&q->lanes[k];query_physical_end(q,command,k,lane->pool,e->close_index[k]);query_virtual_barrier(b,command,VK_PIPELINE_STAGE_2_COPY_BIT,VK_ACCESS_2_TRANSFER_WRITE_BIT);q->copy(command,lane->pool,e->close_index[k],1,lane->results,(uint64_t)e->close_index[k]*lane->stride,lane->stride,VK_QUERY_RESULT_64_BIT|VK_QUERY_RESULT_WAIT_BIT);}
}
static void query_split_resume(struct predicate_batch *b,VkCommandBuffer command,UINT i,PFN_vkCmdResetQueryPool unused_reset,PFN_vkCmdBeginQuery unused_begin){
 (void)unused_reset;(void)unused_begin;if(!b||!b->query_splits)return;struct query_split_batch *q=b->query_splits;const struct query_split_event *e=&q->events[i];
 for(UINT k=0;k<QUERY_LANES;++k)if(e->open_mask&(1u<<k)){query_virtual_barrier(b,command,VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT);q->reset(command,q->lanes[k].pool,e->open_index[k],1);query_physical_begin(q,command,k,q->lanes[k].pool,e->open_index[k]);}
}
static BOOL query_virtual_record(struct predicate_batch *b,VkCommandBuffer command,UINT i,const QLDX12_GRAPHICS_STEP *s){
 if(!b||!b->query_splits||(s->work.kind!=QLDX12_NC_QUERY_BEGIN&&s->work.kind!=QLDX12_NC_QUERY_END))return FALSE;
 struct query_split_batch *q=b->query_splits;const struct query_split_event *event=&q->events[i];UINT index=s->work.query.index;
 if(s->work.kind==QLDX12_NC_QUERY_BEGIN){query_virtual_barrier(b,command,VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT);q->reset(command,s->query_pool,index,1);}
 else{
  const struct query_lane *lane=&q->lanes[event->lane];
  query_virtual_barrier(b,command,VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT,VK_ACCESS_2_SHADER_STORAGE_READ_BIT|VK_ACCESS_2_SHADER_STORAGE_WRITE_BIT);
  struct {VkDeviceAddress source,destination;UINT segments,stride,fields,binary;} args={lane->address+(uint64_t)event->first*lane->stride,s->query_cache_address+(uint64_t)index*lane->stride,event->segments,lane->stride/4,lane->stride/8,s->work.query.data_kind==1};
  b->bind(command,VK_PIPELINE_BIND_POINT_COMPUTE,q->pipeline);q->push(command,q->layout,VK_SHADER_STAGE_COMPUTE_BIT,0,sizeof(args),&args);b->dispatch(command,args.fields,1,1);
  query_virtual_barrier(b,command,VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT,VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_READ_BIT);
  /* A zero-work public query marks availability without allowing two active
   * Vulkan queries of the same type. Resolve overlays the owned GPU result. */
  query_physical_begin(q,command,event->lane,s->query_pool,index);query_physical_end(q,command,event->lane,s->query_pool,index);
 }
 query_split_resume(b,command,i,NULL,NULL);return TRUE;
}
