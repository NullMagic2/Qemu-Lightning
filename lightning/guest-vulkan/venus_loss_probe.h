/* Module: lightning.guest_vulkan.venus_loss_probe
 * Purpose: C ABI declaration for the `#![no_std]` Rust Venus worker-loss probe (`LossProbe`).
 * Created: 2026-10-26
 * Architecture: All atomic pacing and terminal state transitions live in
 * `lightning_contracts::transport::LossProbe` and are exported via `extern "C"`.
 */
#ifndef QLV_VENUS_LOSS_PROBE_H
#define QLV_VENUS_LOSS_PROBE_H
#include <stdbool.h>
#include <stdint.h>

#define QLV_LOSS_PROBE_PERIOD_NS INT64_C(100000000)

enum qlv_loss_answer {
    QLV_LOSS_TRANSIENT = -2,
    QLV_LOSS_UNSUPPORTED = -1,
    QLV_LOSS_LIVE = 0,
    QLV_LOSS_LOST = 1,
};

/* Zero-initialized storage is a valid initial state (first wait probes).
 * Matches `#[repr(C, align(8))] pub struct LossProbe` in `lightning-contracts`. */
struct qlv_loss_probe {
    _Alignas(8) uint8_t lost;
    uint8_t unsupported;
    uint8_t reserved[6];
    int64_t due;
};

_Static_assert(sizeof(struct qlv_loss_probe) == 16, "Rust/C LossProbe size");
_Static_assert(_Alignof(struct qlv_loss_probe) == 8, "Rust/C LossProbe alignment");

bool qlv_loss_probe_due(const struct qlv_loss_probe *probe, int64_t now);
bool qlv_loss_probe_record(const struct qlv_loss_probe *probe, int32_t answer);
#endif
