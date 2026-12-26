/* Native GPU history payload: the first16 bytes are the Windows history
 * header;the8 private bytes retain the selected queue timestamp precision.
 * Vulkan writes contiguous64-bit query results after this header. */
#pragma once
#include <stdint.h>
#include <string.h>
typedef struct QLG_NATIVE_HISTORY_HEADER {
    uint32_t sequence,count,private_bytes,reserved;
    uint32_t precision,private_reserved;
} QLG_NATIVE_HISTORY_HEADER;
_Static_assert(sizeof(QLG_NATIVE_HISTORY_HEADER)==24,"native Windows history header");
#define QLG_NATIVE_HISTORY_ALLOCATION_MAGIC UINT32_C(0x484c5150)
#define QLG_NATIVE_HISTORY_ALLOCATION_VERSION 1u
typedef struct QLG_NATIVE_HISTORY_ALLOCATION_TAG {uint32_t magic,version;} QLG_NATIVE_HISTORY_ALLOCATION_TAG;
_Static_assert(sizeof(QLG_NATIVE_HISTORY_ALLOCATION_TAG)==8,"native history allocation tag");
enum {QLG_HISTORY_OK=0,QLG_HISTORY_INVALID=-1,QLG_HISTORY_SMALL=-2};
/* Offset is a byte offset within the raw timestamp array. Output contains only
 * timestamps. An incomplete successful copy returns the next raw byte offset. */
static inline int qlg_history_format(const void *source,uint32_t source_bytes,
    void *destination,uint32_t destination_bytes,uint32_t offset,
    uint32_t *written,uint32_t *precision,uint32_t *next)
{
    QLG_NATIVE_HISTORY_HEADER header;
    if (!source || source_bytes < sizeof(header))
        return QLG_HISTORY_INVALID;
    memcpy(&header,source,sizeof(header));
    if (header.private_bytes != 8 || header.reserved || header.private_reserved ||
        header.precision < 32 || header.precision > 64 ||
        header.count > (source_bytes-sizeof(header))/sizeof(uint64_t) ||
        offset % sizeof(uint64_t) || offset/sizeof(uint64_t) > header.count)
        return QLG_HISTORY_INVALID;

    const uint32_t first = offset/sizeof(uint64_t), remaining = header.count-first;
    const uint32_t width = header.precision == 32 ? 4 : 8;
    const uint32_t capacity = destination_bytes/width;
    const uint32_t count = remaining < capacity ? remaining : capacity;
    if (remaining && (!destination || !count))
        return QLG_HISTORY_SMALL;
    const unsigned char *timestamps = (const unsigned char*)source+sizeof(header)+offset;
    if (width == 8) {
        if (count)
            memcpy(destination,timestamps,(size_t)count*width);
    } else {
        for (uint32_t i = 0; i < count; ++i) {
            uint64_t raw;
            uint32_t value;
            memcpy(&raw,timestamps+(size_t)i*8,8);
            value = (uint32_t)raw;
            memcpy((unsigned char*)destination+(size_t)i*4,&value,4);
        }
    }
    *written = count;
    *precision = header.precision;
    *next = count == remaining ? 0 : offset+count*8;
    return QLG_HISTORY_OK;
}
