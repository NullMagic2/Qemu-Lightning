/* Internal Vulkan query-pool owners, borrowed only under typed native leases. */
#pragma once
#include <windows.h>
#include <stdint.h>
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>
HRESULT ql_dx12_vk_query_heap_create(VkDevice,PFN_vkGetDeviceProcAddr,uint32_t,uint32_t,uintptr_t*);
void ql_dx12_vk_query_heap_destroy(uintptr_t);
VkQueryPool ql_dx12_vk_query_pool(uintptr_t,VkDevice,uint32_t,uint32_t);

#define QLDX12_QUERY_STATISTICS_MASK ((VkQueryPipelineStatisticFlags)0x7ffu)
typedef HRESULT (*QLDX12_QUERY_CACHE_CREATE)(uintptr_t,uint64_t,uintptr_t*,VkBuffer*);
HRESULT ql_dx12_vk_query_enable_cache(uintptr_t,VkDevice,uintptr_t,QLDX12_QUERY_CACHE_CREATE);
BOOL ql_dx12_vk_query_cache_view(uintptr_t,VkDevice,VkBuffer*,VkDeviceAddress*);
BOOL ql_dx12_vk_query_cache_route(uintptr_t,uint32_t);
void ql_dx12_vk_query_cache_submit(uintptr_t,uint32_t);

static inline uint32_t ql_dx12_query_stride(uint32_t kind){return kind==2?88u:kind==3?16u:8u;}

/* Exact persistent cache allocation only; opaque query pool memory is not estimated. */
BOOL ql_dx12_vk_query_cache_allocation(uintptr_t,uint64_t*,uint32_t*);
