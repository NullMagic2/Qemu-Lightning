/* Pointer-free input to the real WDDM virtual-context callback. The session
 * is an existing Venus connection in the calling process. queue_key is a
 * process-local identity, not authority and never a kernel or user pointer.
 * KMD validates ownership and retains its own generation-qualified token. */
#ifndef QLV_NATIVE_CONTEXT_H
#define QLV_NATIVE_CONTEXT_H
#include <stdint.h>
#define QLV_NATIVE_CONTEXT_MAGIC UINT64_C(0x31585443514e4c51)
#define QLV_NATIVE_CONTEXT_VERSION 1u
typedef struct QLV_NATIVE_CONTEXT {
    uint64_t magic;
    uint32_t version, bytes;
    uint64_t session, queue_key;
} QLV_NATIVE_CONTEXT;
#endif
