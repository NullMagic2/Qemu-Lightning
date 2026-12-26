//! Module: lightning.display.cadence
//! Purpose: Shared monotonic cadence arithmetic for CPU and GPU presentation owners.
//! Created: 2026-12-25

use crate::types::{LIGHTNING_DISPLAY_NANOSECONDS_PER_SECOND, LIGHTNING_SCANOUT_MODE_REFRESH_HZ};

pub const DEFAULT_PERIOD_NS: u32 =
    LIGHTNING_DISPLAY_NANOSECONDS_PER_SECOND / LIGHTNING_SCANOUT_MODE_REFRESH_HZ;
pub const MAXIMUM_CLOCK_NS: u64 = i64::MAX as u64;

const MINIMUM_REFRESH_MILLIHZ: u32 = 1_000;
const MAXIMUM_REFRESH_MILLIHZ: u32 = 360_000;
const NANOSECONDS_TIMES_MILLIHERTZ: u64 = LIGHTNING_DISPLAY_NANOSECONDS_PER_SECOND as u64 * 1_000;

pub fn refresh_period(millihz: u32) -> u32 {
    if (MINIMUM_REFRESH_MILLIHZ..=MAXIMUM_REFRESH_MILLIHZ).contains(&millihz) {
        ((NANOSECONDS_TIMES_MILLIHERTZ + millihz as u64 - 1) / millihz as u64) as u32
    } else {
        DEFAULT_PERIOD_NS
    }
}

pub fn advance_deadline(previous: u64, now: u64, mut period: u32) -> u64 {
    let origin = previous.min(MAXIMUM_CLOCK_NS);
    let bounded_now = now.min(MAXIMUM_CLOCK_NS);
    if period == 0 {
        period = DEFAULT_PERIOD_NS;
    }
    let period_u64 = period as u64;
    let missed = if bounded_now >= origin {
        (bounded_now - origin) / period_u64
    } else {
        0
    };
    let available = MAXIMUM_CLOCK_NS - origin;
    if missed < available / period_u64 {
        origin + (missed + 1) * period_u64
    } else {
        MAXIMUM_CLOCK_NS
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn lightning_display_refresh_period(millihz: u32) -> u32 {
    refresh_period(millihz)
}

#[unsafe(no_mangle)]
pub extern "C" fn lightning_display_advance_deadline(
    previous: u64,
    now: u64,
    period: u32,
) -> u64 {
    advance_deadline(previous, now, period)
}
