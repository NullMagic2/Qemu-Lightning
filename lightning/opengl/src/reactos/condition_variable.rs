// Module: qemu_lightning.opengl.reactos.condition_variable
// Purpose: Bounded, lossless FIFO condition variable with capacity limit and pre-wait notification safety.
// Created: 2026-12-25
// Architecture: Pure-Rust replacement for reactos_condition_variable.cpp and reactos_condition_variable_tests.cpp.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

pub const CONDITION_WAITER_LIMIT: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitOutcome {
    Notified,
    Timeout,
    CapacityExceeded,
}

struct WaiterSlot {
    notified: Mutex<bool>,
    signal: Condvar,
}

impl WaiterSlot {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            notified: Mutex::new(false),
            signal: Condvar::new(),
        })
    }

    fn signal_one(&self) {
        let mut flag = self.notified.lock().expect("waiter mutex poisoned");
        *flag = true;
        self.signal.notify_one();
    }

    fn wait_timeout(&self, timeout: Option<Duration>) -> bool {
        let mut flag = self.notified.lock().expect("waiter mutex poisoned");
        if *flag {
            return true;
        }
        match timeout {
            None => {
                while !*flag {
                    flag = self.signal.wait(flag).expect("waiter condvar poisoned");
                }
                true
            }
            Some(dur) => {
                let (guard, _) = self
                    .signal
                    .wait_timeout_while(flag, dur, |done| !*done)
                    .expect("waiter condvar poisoned");
                *guard
            }
        }
    }
}

/// Bounded FIFO condition variable mirroring the NT5 retained-event waiter semantics:
/// - Capacity bounded to `CONDITION_WAITER_LIMIT` (64) concurrent sleepers.
/// - Oldest waiter is woken first on `wake_one()`.
/// - A `wake_one()`/`wake_all()` that happens right after releasing the caller lock
///   and before entering the OS wait is never lost.
#[derive(Default)]
pub struct BoundedConditionVariable {
    queue: Mutex<VecDeque<Arc<WaiterSlot>>>,
}

impl BoundedConditionVariable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sleeps until notified or `timeout` elapses, releasing `release_lock()` before blocking
    /// and re-acquiring `acquire_lock()` before returning.
    pub fn sleep_with_lock<R, A>(
        &self,
        timeout: Option<Duration>,
        release_lock: R,
        acquire_lock: A,
    ) -> WaitOutcome
    where
        R: FnOnce(),
        A: FnOnce(),
    {
        let slot = WaiterSlot::new();
        {
            let mut q = self.queue.lock().expect("condvar queue poisoned");
            if q.len() >= CONDITION_WAITER_LIMIT {
                return WaitOutcome::CapacityExceeded;
            }
            q.push_back(Arc::clone(&slot));
        }
        release_lock();
        let _ = slot.wait_timeout(timeout);
        let notified = {
            let mut q = self.queue.lock().expect("condvar queue poisoned");
            let was_notified = *slot.notified.lock().expect("waiter mutex poisoned");
            if !was_notified {
                if let Some(pos) = q.iter().position(|w| Arc::ptr_eq(w, &slot)) {
                    q.remove(pos);
                }
            }
            was_notified
        };
        acquire_lock();
        if notified {
            WaitOutcome::Notified
        } else {
            WaitOutcome::Timeout
        }
    }

    pub fn wake_one(&self) -> bool {
        let mut q = self.queue.lock().expect("condvar queue poisoned");
        let Some(oldest) = q.pop_front() else {
            return false;
        };
        oldest.signal_one();
        true
    }

    pub fn wake_all(&self) -> usize {
        let mut q = self.queue.lock().expect("condvar queue poisoned");
        let count = q.len();
        while let Some(waiter) = q.pop_front() {
            waiter.signal_one();
        }
        count
    }

    pub fn queued_len(&self) -> usize {
        self.queue.lock().expect("condvar queue poisoned").len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::thread;

    #[test]
    fn pre_wait_notification_is_never_lost_and_timeout_removes_waiter() {
        let cv = Arc::new(BoundedConditionVariable::new());
        let cv_wake = Arc::clone(&cv);
        let lock_released = Arc::new(AtomicBool::new(false));
        let lock_reacquired = Arc::new(AtomicBool::new(false));
        let rel = Arc::clone(&lock_released);
        let acq = Arc::clone(&lock_reacquired);

        // Force pre-wait notification right inside release_lock before entering OS wait.
        let outcome = cv.sleep_with_lock(
            Some(Duration::from_secs(2)),
            move || {
                rel.store(true, Ordering::SeqCst);
                assert!(cv_wake.wake_one());
            },
            move || {
                acq.store(true, Ordering::SeqCst);
            },
        );
        assert_eq!(outcome, WaitOutcome::Notified);
        assert!(lock_released.load(Ordering::SeqCst));
        assert!(lock_reacquired.load(Ordering::SeqCst));
        assert_eq!(cv.queued_len(), 0);

        // Zero timeout returns Timeout and removes waiter cleanly.
        let timed_out = cv.sleep_with_lock(Some(Duration::from_millis(1)), || {}, || {});
        assert_eq!(timed_out, WaitOutcome::Timeout);
        assert_eq!(cv.queued_len(), 0);
    }

    #[test]
    fn wake_all_wakes_multiple_threads_and_enforces_capacity_limit() {
        let cv = Arc::new(BoundedConditionVariable::new());
        let woke = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let cv = Arc::clone(&cv);
            let woke = Arc::clone(&woke);
            handles.push(thread::spawn(move || {
                let res = cv.sleep_with_lock(Some(Duration::from_secs(5)), || {}, || {});
                if res == WaitOutcome::Notified {
                    woke.fetch_add(1, Ordering::SeqCst);
                }
            }));
        }
        while cv.queued_len() < 8 {
            thread::yield_now();
        }
        assert_eq!(cv.wake_all(), 8);
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(woke.load(Ordering::SeqCst), 8);

        // Capacity bound check
        {
            let mut q = cv.queue.lock().unwrap();
            for _ in 0..CONDITION_WAITER_LIMIT {
                q.push_back(WaiterSlot::new());
            }
        }
        assert_eq!(
            cv.sleep_with_lock(Some(Duration::from_millis(1)), || {}, || {}),
            WaitOutcome::CapacityExceeded
        );
        assert_eq!(cv.wake_all(), CONDITION_WAITER_LIMIT);
    }
}
