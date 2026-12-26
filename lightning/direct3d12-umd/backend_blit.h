/* Native floating-point color blits;ordinary queue receipts own helper objects. */
#pragma once
#include <windows.h>
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>
#include "native_command_contract.h"
typedef struct QLDX12_BLIT_INFO {
 VkImage source,destination;
 VkFormat source_format,destination_format;
 VkExtent2D source_extent,destination_extent;
 VkImageSubresourceLayers source_part,destination_part;
 UINT source_samples;
 BOOL source_opaque_alpha;
 VkImageLayout source_idle;
 QLDX12_NC_IMAGE_BLIT_INPUT input;
} QLDX12_BLIT_INFO;
typedef struct QLDX12_BLIT QLDX12_BLIT;
HRESULT ql_dx12_blit_prepare(VkDevice,PFN_vkGetDeviceProcAddr,const QLDX12_BLIT_INFO*,QLDX12_BLIT**);
void ql_dx12_blit_record(QLDX12_BLIT**,VkCommandBuffer);
void ql_dx12_blit_release(QLDX12_BLIT**);
