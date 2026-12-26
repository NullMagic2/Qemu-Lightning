/*
Module: qemu_lightning.opengl.windows_queue_barrier_shim
Purpose: Minimal plain-C two-phase barrier shim over Mesa's C11 util_barrier struct.
Created: 2026-12-25
Architecture: Zero C++. Replaces windows_queue_barrier.cpp.
*/
#include "windows_queue_barrier.hpp"
#include "util/u_thread.h"
#include <stdlib.h>

bool ql_windows_barrier_wait(void *storage) {
    util_barrier *barrier = (util_barrier *)storage;
    const unsigned releasing = 1u << (sizeof(unsigned) * 8u - 1u);
    uint64_t sequence;
    bool last;

    if (!barrier || !barrier->count || barrier->count >= releasing ||
            mtx_lock(&barrier->mutex) != thrd_success) {
        abort();
    }
    while ((barrier->waiters & releasing) != 0) {
        if (cnd_wait(&barrier->condvar, &barrier->mutex) != thrd_success) abort();
    }
    sequence = barrier->sequence;
    ++barrier->waiters;
    if (barrier->waiters == barrier->count) {
        barrier->waiters |= releasing;
        ++barrier->sequence;
        cnd_broadcast(&barrier->condvar);
    } else {
        while (sequence == barrier->sequence) {
            if (cnd_wait(&barrier->condvar, &barrier->mutex) != thrd_success) abort();
        }
    }
    --barrier->waiters;
    last = barrier->waiters == releasing;
    if (last) {
        barrier->waiters = 0;
        cnd_broadcast(&barrier->condvar);
    }
    mtx_unlock(&barrier->mutex);
    return last;
}
