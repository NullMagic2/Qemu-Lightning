/* Private native-job Escape framing. Contains values and serialized protocol
 * bytes only. STAGE copies the payload; CANCEL is valid before OS admission.
 * A job token is not a completion fence. The OS DMA packet carries a ticket
 * naming this exact immutable payload in the bound native WDDM context. */
#ifndef QLV_NATIVE_JOB_H
#define QLV_NATIVE_JOB_H
#include <stdint.h>
#define QLV_NATIVE_JOB_MAGIC UINT64_C(0x31424f4a4e4c5151)
#define QLV_NATIVE_COMMAND_MAGIC UINT64_C(0x31444d434e4c5151)
#define QLV_NATIVE_JOB_VERSION 1u
#define QLV_NATIVE_JOB_STAGE 1u
#define QLV_NATIVE_JOB_CANCEL 2u
#define QLV_NATIVE_JOB_SLOTS 64u
typedef struct QLV_NATIVE_JOB_PACKET {
    uint64_t magic;
    uint32_t version, operation;
    uint32_t bytes, command_bytes;
    uint64_t session, queue_key, job;
    uint32_t ring_index, sync_count;
    uint64_t reserved;
} QLV_NATIVE_JOB_PACKET;
/* Immutable queue launch opcode in the resident command allocation. The
 * submission-private QLV_NATIVE_COMMAND names the particular owned payload.
 * Reusing this read-only launch header never overwrites an in-flight ticket. */
#define QLV_NATIVE_LAUNCH_MAGIC UINT64_C(0x3148434e4c4c5151)
typedef struct QLV_NATIVE_LAUNCH_PACKET {
    uint64_t magic;
    uint32_t version, bytes;
    uint64_t queue_key, reserved;
} QLV_NATIVE_LAUNCH_PACKET;
typedef struct QLV_NATIVE_COMMAND {
    uint64_t magic;
    uint32_t version, bytes;
    uint64_t job, reserved;
} QLV_NATIVE_COMMAND;
#endif
