// Module: qemu_lightning.opengl.windows.queue_barrier
// Purpose: Two-phase barrier giving one-shot destruction ownership only to the final departing waiter.
// Created: 2026-12-25
// Architecture: Pure-Rust model & multi-threaded verification replacing windows_queue_barrier_tests.cpp.

use std::sync::{Condvar, Mutex};

const RELEASING: u32 = 1u32 << 31;

struct State {
    count: u32,
    waiters: u32,
    sequence: u64,
}

pub struct TwoPhaseBarrier {
    lock: Mutex<State>,
    condvar: Condvar,
}

impl TwoPhaseBarrier {
    pub fn new(count: u32) -> Self {
        assert!(count > 0 && count < RELEASING, "invalid barrier participant count");
        Self {
            lock: Mutex::new(State {
                count,
                waiters: 0,
                sequence: 0,
            }),
            condvar: Condvar::new(),
        }
    }

    /// Waits for all `count` participants. Returns `true` for **exactly one** participant:
    /// the final waiter to depart the release phase, which may safely destroy a one-shot barrier.
    pub fn wait(&self) -> bool {
        let mut st = self.lock.lock().expect("barrier mutex poisoned");
        while (st.waiters & RELEASING) != 0 {
            st = self.condvar.wait(st).expect("barrier condvar poisoned");
        }
        let seq = st.sequence;
        st.waiters += 1;
        if st.waiters == st.count {
            st.waiters |= RELEASING;
            st.sequence = st.sequence.wrapping_add(1);
            self.condvar.notify_all();
        } else {
            while seq == st.sequence {
                st = self.condvar.wait(st).expect("barrier condvar poisoned");
            }
        }
        st.waiters -= 1;
        let last = st.waiters == RELEASING;
        if last {
            st.waiters = 0;
            self.condvar.notify_all();
        }
        last
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;
    use std::thread;

    fn run_scenario(reusable: bool, destroy_immediately: bool) {
        const PARTICIPANTS: usize = 4;
        const ROUNDS: usize = 256;

        let barriers: Vec<Mutex<Option<Arc<TwoPhaseBarrier>>>> = (0..if reusable { 1 } else { ROUNDS })
            .map(|_| Mutex::new(Some(Arc::new(TwoPhaseBarrier::new(PARTICIPANTS as u32)))))
            .collect();
        let barriers = Arc::new(barriers);
        let owners: Arc<Vec<AtomicU32>> = Arc::new((0..ROUNDS).map(|_| AtomicU32::new(0)).collect());

        let handles: Vec<_> = (0..PARTICIPANTS)
            .map(|_| {
                let barriers = Arc::clone(&barriers);
                let owners = Arc::clone(&owners);
                thread::spawn(move || {
                    for round in 0..ROUNDS {
                        let slot = if reusable { 0 } else { round };
                        let b = barriers[slot].lock().unwrap().clone().expect("barrier alive");
                        if b.wait() {
                            owners[round].fetch_add(1, Ordering::Relaxed);
                            if destroy_immediately {
                                *barriers[slot].lock().unwrap() = None;
                            }
                        }
                    }
                })
            })
            .collect();

        for h in handles {
            h.join().expect("participant thread panicked");
        }
        for (round, count) in owners.iter().enumerate() {
            assert_eq!(count.load(Ordering::Relaxed), 1, "round {round} had != 1 owner");
        }
    }

    #[test]
    fn two_phase_barrier_one_shot_reusable_and_immediate_destroy() {
        run_scenario(false, false);
        run_scenario(true, false);
        run_scenario(false, true);
    }
}
