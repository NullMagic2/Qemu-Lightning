// Module: qemu_lightning.opengl.reactos.phase
// Purpose: Aggregate shared-user-data ticks across frame boundaries with saturation & wrap safety.
// Created: 2026-12-25
// Architecture: Pure-Rust replacement for reactos_phase.cpp and reactos_phase_tests.cpp.

use crate::win_ffi::sys;
use std::sync::Mutex;

pub const PHASE_COUNT: usize = 8;
pub const REPORT_INTERVAL_MS: u32 = 1000;
pub const MAXIMUM_INTERVAL_MS: u32 = u32::MAX / 2;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct PhaseCounter {
    pub calls: u64,
    pub total_ms: u64,
    pub maximum_ms: u32,
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct PhaseSnapshot {
    pub phases: [PhaseCounter; PHASE_COUNT],
    pub frames: u64,
    pub total_frames: u64,
    pub elapsed_ms: u64,
    pub interval_ms: u32,
    pub saturated: bool,
}

impl PhaseSnapshot {
    pub fn format_line(&self, cpu_available: bool, kernel_ms: u64, user_ms: u64) -> String {
        let mut out = format!(
            "QLPHASE interval_ms {} frames {} total_frames {} elapsed_ms {} saturated {} cpu_available {} cpu_kernel_ms {} cpu_user_ms {}",
            self.interval_ms,
            self.frames,
            self.total_frames,
            self.elapsed_ms,
            u32::from(self.saturated),
            u32::from(cpu_available),
            kernel_ms,
            user_ms
        );
        for (idx, p) in self.phases.iter().enumerate() {
            out.push_str(&format!(
                " p{idx}_calls {} p{idx}_ms {} p{idx}_max {}",
                p.calls, p.total_ms, p.maximum_ms
            ));
        }
        out.push('\n');
        out
    }
}

#[derive(Default)]
pub struct PhaseAggregator {
    counters: PhaseSnapshot,
    interval_begin: u32,
    armed: bool,
}

impl PhaseAggregator {
    pub fn new() -> Self {
        Self::default()
    }

    fn saturating_add(val: &mut u64, inc: u64, saturated: &mut bool) {
        match val.checked_add(inc) {
            Some(next) => *val = next,
            None => {
                *val = u64::MAX;
                *saturated = true;
            }
        }
    }

    pub fn record_phase(&mut self, phase: usize, start_tick: u32, now_tick: u32) {
        if !self.armed || phase >= PHASE_COUNT {
            return;
        }
        let elapsed = now_tick.wrapping_sub(start_tick);
        if elapsed > MAXIMUM_INTERVAL_MS {
            return;
        }
        let mut sat = self.counters.saturated;
        let c = &mut self.counters.phases[phase];
        Self::saturating_add(&mut c.calls, 1, &mut sat);
        Self::saturating_add(&mut c.total_ms, elapsed as u64, &mut sat);
        if elapsed > c.maximum_ms {
            c.maximum_ms = elapsed;
        }
        self.counters.saturated = sat;
    }

    pub fn record_frame(&mut self, now_tick: u32) -> Option<PhaseSnapshot> {
        if !self.armed {
            self.counters = PhaseSnapshot::default();
            self.interval_begin = now_tick;
            self.armed = true;
            return None;
        }
        let mut sat = self.counters.saturated;
        Self::saturating_add(&mut self.counters.frames, 1, &mut sat);
        Self::saturating_add(&mut self.counters.total_frames, 1, &mut sat);
        let elapsed = now_tick.wrapping_sub(self.interval_begin);
        if (REPORT_INTERVAL_MS..=MAXIMUM_INTERVAL_MS).contains(&elapsed) {
            Self::saturating_add(&mut self.counters.elapsed_ms, elapsed as u64, &mut sat);
            self.counters.saturated = sat;
            let mut sample = self.counters.clone();
            sample.interval_ms = elapsed;
            self.counters.phases = [PhaseCounter::default(); PHASE_COUNT];
            self.counters.frames = 0;
            self.interval_begin = now_tick;
            Some(sample)
        } else if elapsed > MAXIMUM_INTERVAL_MS {
            self.counters.saturated = sat;
            self.interval_begin = now_tick;
            self.counters.phases = [PhaseCounter::default(); PHASE_COUNT];
            self.counters.frames = 0;
            None
        } else {
            self.counters.saturated = sat;
            None
        }
    }
}

static GLOBAL_PHASE: Mutex<Option<PhaseAggregator>> = Mutex::new(None);

#[no_mangle]
pub extern "C" fn ql_nt5_phase_begin() -> u32 {
    unsafe { sys::GetTickCount() }
}

#[no_mangle]
pub extern "C" fn ql_nt5_phase_end(phase: u32, tick: u32) {
    let now = unsafe { sys::GetTickCount() };
    if let Ok(mut guard) = GLOBAL_PHASE.lock() {
        guard
            .get_or_insert_with(PhaseAggregator::new)
            .record_phase(phase as usize, tick, now);
    }
}

#[no_mangle]
pub extern "C" fn ql_nt5_phase_frame() {
    let now = unsafe { sys::GetTickCount() };
    let sample = GLOBAL_PHASE.lock().ok().and_then(|mut guard| {
        guard.get_or_insert_with(PhaseAggregator::new).record_frame(now)
    });
    if let Some(snap) = sample {
        let mut line = snap.format_line(false, 0, 0).into_bytes();
        line.push(0);
        unsafe { sys::OutputDebugStringA(line.as_ptr()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_aggregator_handles_wraparound_and_reports_exact_totals() {
        let mut agg = PhaseAggregator::new();
        // Unarmed phases are ignored
        agg.record_phase(0, 100, 120);
        assert!(agg.record_frame(u32::MAX - 500).is_none());

        agg.record_phase(0, u32::MAX - 400, u32::MAX - 350);
        agg.record_phase(0, u32::MAX - 10, 15); // wrap across 32-bit tick boundary: 26 ms
        agg.record_phase(PHASE_COUNT, 0, 10); // out-of-range ignored
        assert!(agg.record_frame(200).is_none()); // elapsed = 701 ms < 1000
        let snap = agg.record_frame(600).expect("interval elapsed >= 1000 ms");
        assert_eq!(snap.interval_ms, 1101);
        assert_eq!(snap.frames, 2);
        assert_eq!(snap.total_frames, 2);
        assert_eq!(snap.phases[0].calls, 2);
        assert_eq!(snap.phases[0].total_ms, 76);
        assert_eq!(snap.phases[0].maximum_ms, 50);
        let line = snap.format_line(true, 12, 34);
        assert!(line.contains("QLPHASE interval_ms 1101 frames 2"));
        assert!(line.contains("p0_calls 2 p0_ms 76 p0_max 50"));
    }
}
