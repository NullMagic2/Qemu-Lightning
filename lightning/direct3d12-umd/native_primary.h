/* Paired native PRIMARY display metadata; public WDK layouts stay unchanged. */
#pragma once
#include <stdint.h>
typedef struct QLDX12_NATIVE_PRIMARY_INFO {
    uint32_t allocation,shared_id,width,height,pitch,offset,format,reserved;
} QLDX12_NATIVE_PRIMARY_INFO;
_Static_assert(sizeof(QLDX12_NATIVE_PRIMARY_INFO)==32,"Rust PRIMARY snapshot");

#include "../guest-vulkan/native_present_packet.h"
typedef struct QLDX12_NATIVE_PRESENT_INPUT {
    uintptr_t source;uint64_t source_cookie;
    uintptr_t destination;uint64_t destination_cookie;
    uint32_t source_subresource,destination_subresource,rect_count,reserved;
    uintptr_t rects;
} QLDX12_NATIVE_PRESENT_INPUT;
typedef struct QLDX12_NATIVE_PRESENT_OUTPUT {
    uint32_t source_allocation,destination_allocation;
    uintptr_t context;
    uint32_t added_work,reserved;
    QLV_NATIVE_PRESENT_PACKET packet;
} QLDX12_NATIVE_PRESENT_OUTPUT;
