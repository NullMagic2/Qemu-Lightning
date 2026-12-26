/* Native UMD composition is executed on the returned WDDM context before
 * this zero-work KMD Present marker. GPU memory is never a CPU framebuffer. */
#pragma once
#define QLV_NATIVE_PRESENT_MAGIC 0x31544e5352504c51ull
#define QLV_NATIVE_PRESENT_VERSION 1u
typedef struct QLV_NATIVE_PRESENT_PACKET {
    unsigned long long magic;
    unsigned int version,bytes,source_blob,destination_blob,source_subresource,destination_subresource;
} QLV_NATIVE_PRESENT_PACKET;
_Static_assert(sizeof(QLV_NATIVE_PRESENT_PACKET)==32,"paired native composition marker");
