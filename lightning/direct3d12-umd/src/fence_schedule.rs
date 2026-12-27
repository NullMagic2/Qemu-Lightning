//! Module: lightning.direct3d12_umd.fence_schedule
//! Purpose: Order bounded native queue waits, execution and observable signals.
//! Created: 2026-11-06
//! Architecture: Pure scheduling policy. Native ownership retains queued objects;
//! the pump supplies nonblocking fence reads, real submission and OS signaling.

pub const QUEUE_CAPACITY: usize = 32;
pub const OPERATION_CAPACITY: usize = 256;
pub const INVALID: i32 = 0x8007_0057u32 as i32;
pub const NO_MEMORY: i32 = 0x8007_000Eu32 as i32;
pub const BUSY: i32 = 0x887A_000Au32 as i32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Wait { fence: u64, value: u64 },
    Signal { fence: u64, value: u64 },
    Execute { list: usize, cookie: u64 },
    Map { resource: usize, cookie: u64 },
}
#[derive(Clone, Copy)]
struct Entry {
    sequence: u64,
    queue: u64,
    operation: Operation,
    /// A successful wait is latched before later fence rewinds can hide it.
    satisfied: bool,
    in_progress: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket {
    pub sequence: u64,
    pub queue: u64,
    pub operation: Operation,
}

pub struct Schedule {
    entries: [Option<Entry>; OPERATION_CAPACITY],
    active_count: usize,
    next_sequence: u64,
    /// A stable round-robin cursor avoids starvation of ready queues.
    cursor: usize,
}
impl Default for Schedule {
    fn default() -> Self {
        Self::new()
    }
}
impl Schedule {
    pub const fn new() -> Self {
        Self {
            entries: [None; OPERATION_CAPACITY],
            active_count: 0,
            next_sequence: 1,
            cursor: 0,
        }
    }
    #[inline]
    pub fn is_empty_all(&self) -> bool {
        self.active_count == 0
    }
    pub fn empty(&self, queue: u64) -> bool {
        self.active_count == 0
            || !self
                .entries
                .iter()
                .flatten()
                .any(|entry| entry.queue == queue)
    }
    /// Immutable ownership query while the outer shared policy lock is held.
    /// An in-progress ticket's caller may mutate its owned payload unlocked.
    #[allow(dead_code)]
    pub fn in_progress(&self, sequence: u64) -> bool {
        self.active_count != 0
            && self
                .entries
                .iter()
                .flatten()
                .any(|e| e.sequence == sequence && e.in_progress)
    }
    pub fn contains_fence(&self, fence: u64) -> bool {
        self.active_count != 0
            && self.entries.iter().flatten().any(|entry| {
                matches!(entry.operation, Operation::Wait { fence: target, .. } |
                    Operation::Signal { fence: target, .. } if target == fence)
            })
    }
    /// Ownership must be acquired before enqueue and released only after commit
    /// or explicit cancellation. Admission failure changes no pending operation.
    pub fn enqueue(&mut self, queue: u64, operation: Operation) -> Result<u64, i32> {
        if queue == 0
            || matches!(
                operation,
                Operation::Wait { fence: 0, .. }
                    | Operation::Signal { fence: 0, .. }
                    | Operation::Execute { list: 0, .. }
                    | Operation::Execute { cookie: 0, .. }
                    | Operation::Map { resource: 0, .. }
                    | Operation::Map { cookie: 0, .. }
            )
        {
            return Err(INVALID);
        }
        if self.active_count >= OPERATION_CAPACITY {
            return Err(NO_MEMORY);
        }
        let index = self
            .entries
            .iter()
            .position(Option::is_none)
            .ok_or(NO_MEMORY)?;
        let sequence = self.next_sequence;
        let next = sequence.checked_add(1).ok_or(NO_MEMORY)?;
        self.entries[index] = Some(Entry {
            sequence,
            queue,
            operation,
            satisfied: false,
            in_progress: false,
        });
        self.active_count += 1;
        self.next_sequence = next;
        Ok(sequence)
    }
    /// Observe all armed waits, including waits behind other work. A value that
    /// was reached is never forgotten when a subsequent signal rewinds it.
    /// Reads are performed outside ownership locks by the outer pump.
    pub fn observe_fence(&mut self, fence: u64, completed: u64) {
        if self.active_count == 0 {
            return;
        }
        for entry in self.entries.iter_mut().flatten() {
            if let Operation::Wait {
                fence: target,
                value,
            } = entry.operation
            {
                if target == fence && completed >= value {
                    entry.satisfied = true;
                }
            }
        }
    }
    /// An OS asynchronous waiter captures intermediate values across processes.
    /// Its one-shot event remains signaled even if the shared fence rewinds.
    pub fn observe_wait(&mut self, sequence: u64) {
        if self.active_count == 0 {
            return;
        }
        if let Some(entry) = self.entries.iter_mut().flatten().find(|entry| {
            entry.sequence == sequence && matches!(entry.operation, Operation::Wait { .. })
        }) {
            entry.satisfied = true;
        }
    }
    /// Called only after the outer owner excludes its pump and proves terminal
    /// failure or explicit cancellation. The returned operation still owns its
    /// external references until the caller releases them.
    pub fn cancel_head(&mut self, queue: u64) -> Result<Option<Ticket>, i32> {
        if self.active_count == 0 {
            return Ok(None);
        }
        let Some(head) = self.head(queue) else {
            return Ok(None);
        };
        let index = self
            .entries
            .iter()
            .position(|entry| entry.is_some_and(|entry| entry.sequence == head.sequence))
            .unwrap();
        if self.entries[index].unwrap().in_progress {
            return Err(BUSY);
        }
        self.entries[index] = None;
        self.active_count -= 1;
        Ok(Some(head))
    }
    pub fn head(&self, queue: u64) -> Option<Ticket> {
        if self.active_count == 0 {
            return None;
        }
        self.entries
            .iter()
            .flatten()
            .filter(|entry| entry.queue == queue)
            .min_by_key(|entry| entry.sequence)
            .map(|entry| Ticket {
                sequence: entry.sequence,
                queue,
                operation: entry.operation,
            })
    }
    #[inline]
    fn is_queue_head(&self, queue: u64, sequence: u64) -> bool {
        !self
            .entries
            .iter()
            .flatten()
            .any(|other| other.queue == queue && other.sequence < sequence)
    }
    /// Select only per-queue heads. Blocked waits do not block other queues.
    /// One ticket remains reserved until the caller commits or returns it.
    pub fn next(&mut self, queue_ready: impl Fn(u64, Operation) -> bool) -> Option<Ticket> {
        if self.active_count == 0 {
            return None;
        }
        for step in 0..OPERATION_CAPACITY {
            let index = (self.cursor + step) % OPERATION_CAPACITY;
            let Some(entry) = self.entries[index] else {
                continue;
            };
            // Check cheap O(1) entry state before queue readiness or head scan.
            if entry.in_progress
                || (matches!(entry.operation, Operation::Wait { .. }) && !entry.satisfied)
                || !queue_ready(entry.queue, entry.operation)
                || !self.is_queue_head(entry.queue, entry.sequence)
            {
                continue;
            }
            self.entries[index].as_mut().unwrap().in_progress = true;
            self.cursor = (index + 1) % OPERATION_CAPACITY;
            return Some(Ticket {
                sequence: entry.sequence,
                queue: entry.queue,
                operation: entry.operation,
            });
        }
        None
    }
    /// Callbacks must report acceptance separately from errors after acceptance.
    /// A committed signal is never replayed, even when a later probe fails.
    pub fn finish(&mut self, ticket: Ticket, accepted: bool) -> Result<(), i32> {
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| {
                entry.is_some_and(|entry| {
                    entry.sequence == ticket.sequence
                        && entry.queue == ticket.queue
                        && entry.operation == ticket.operation
                        && entry.in_progress
                })
            })
            .ok_or(INVALID)?;
        if accepted {
            *entry = None;
            self.active_count -= 1;
        } else {
            entry.as_mut().unwrap().in_progress = false;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const PRODUCER: u64 = 1;
    const CONSUMER: u64 = 2;
    const INDEPENDENT: u64 = 3;
    const FENCE: u64 = 10;
    fn signal(value: u64) -> Operation {
        Operation::Signal {
            fence: FENCE,
            value,
        }
    }
    #[test]
    fn blocked_consumer_does_not_block_producer_or_independent_work() {
        let mut schedule = Schedule::new();
        schedule
            .enqueue(
                CONSUMER,
                Operation::Wait {
                    fence: FENCE,
                    value: 7,
                },
            )
            .unwrap();
        schedule.enqueue(CONSUMER, signal(8)).unwrap();
        schedule.enqueue(PRODUCER, signal(7)).unwrap();
        schedule
            .enqueue(
                INDEPENDENT,
                Operation::Execute {
                    list: 100,
                    cookie: 9,
                },
            )
            .unwrap();
        let producer = schedule.next(|_, _| true).unwrap();
        assert_eq!(producer.queue, PRODUCER);
        schedule.observe_fence(FENCE, 7);
        schedule.finish(producer, true).unwrap();
        let independent = schedule.next(|_, _| true).unwrap();
        assert_eq!(independent.queue, INDEPENDENT);
        schedule.finish(independent, true).unwrap();
        let wait = schedule.next(|_, _| true).unwrap();
        assert_eq!(wait.queue, CONSUMER);
        schedule.finish(wait, true).unwrap();
        let consumer = schedule.next(|_, _| true).unwrap();
        assert_eq!(consumer.operation, signal(8));
    }
    #[test]
    fn observed_intermediate_values_survive_repeated_updates_and_rewinds() {
        let mut schedule = Schedule::new();
        schedule.enqueue(PRODUCER, signal(9)).unwrap();
        schedule.enqueue(PRODUCER, signal(9)).unwrap();
        schedule.enqueue(PRODUCER, signal(2)).unwrap();
        schedule
            .enqueue(
                CONSUMER,
                Operation::Wait {
                    fence: FENCE,
                    value: 8,
                },
            )
            .unwrap();
        for value in [9, 9, 2] {
            let ticket = schedule.next(|queue, _| queue == PRODUCER).unwrap();
            assert_eq!(ticket.operation, signal(value));
            schedule.observe_fence(FENCE, value);
            schedule.finish(ticket, true).unwrap();
        }
        assert!(schedule.next(|queue, _| queue == CONSUMER).is_some());
    }
    #[test]
    fn failed_callbacks_retry_exact_ticket_without_dropping_later_work() {
        let mut schedule = Schedule::new();
        schedule.enqueue(PRODUCER, signal(3)).unwrap();
        schedule.enqueue(PRODUCER, signal(4)).unwrap();
        let first = schedule.next(|_, _| true).unwrap();
        assert!(schedule.next(|_, _| true).is_none());
        schedule.finish(first, false).unwrap();
        assert_eq!(schedule.next(|_, _| true), Some(first));
        schedule.finish(first, true).unwrap();
        assert_eq!(schedule.finish(first, true), Err(INVALID));
        assert_eq!(schedule.next(|_, _| true).unwrap().operation, signal(4));
    }
    #[test]
    fn capacities_and_inflight_queue_order_are_explicit() {
        let mut schedule = Schedule::new();
        for _ in 0..OPERATION_CAPACITY {
            schedule.enqueue(PRODUCER, signal(1)).unwrap();
        }
        assert_eq!(schedule.enqueue(PRODUCER, signal(2)), Err(NO_MEMORY));
        assert!(schedule.contains_fence(FENCE));
        assert!(schedule.next(|_, _| false).is_none());
        assert!(!schedule.empty(PRODUCER));
        assert!(schedule.empty(CONSUMER));
    }

    #[test]
    fn cross_queue_direct_compute_copy_pipeline_unification() {
        const DIRECT: u64 = 101;
        const COMPUTE: u64 = 102;
        const COPY: u64 = 103;
        const FENCE_DC: u64 = 201;
        const FENCE_CC: u64 = 202;
        const FENCE_DONE: u64 = 203;

        let mut schedule = Schedule::new();
        // DIRECT: Execute(1) -> Signal(FENCE_DC, 1)
        schedule
            .enqueue(DIRECT, Operation::Execute { list: 1, cookie: 1 })
            .unwrap();
        schedule
            .enqueue(
                DIRECT,
                Operation::Signal {
                    fence: FENCE_DC,
                    value: 1,
                },
            )
            .unwrap();
        // COMPUTE: Wait(FENCE_DC, 1) -> Execute(2) -> Signal(FENCE_CC, 1)
        schedule
            .enqueue(
                COMPUTE,
                Operation::Wait {
                    fence: FENCE_DC,
                    value: 1,
                },
            )
            .unwrap();
        schedule
            .enqueue(COMPUTE, Operation::Execute { list: 2, cookie: 2 })
            .unwrap();
        schedule
            .enqueue(
                COMPUTE,
                Operation::Signal {
                    fence: FENCE_CC,
                    value: 1,
                },
            )
            .unwrap();
        // COPY: Wait(FENCE_CC, 1) -> Execute(3) -> Signal(FENCE_DONE, 1)
        schedule
            .enqueue(
                COPY,
                Operation::Wait {
                    fence: FENCE_CC,
                    value: 1,
                },
            )
            .unwrap();
        schedule
            .enqueue(COPY, Operation::Execute { list: 3, cookie: 3 })
            .unwrap();
        schedule
            .enqueue(
                COPY,
                Operation::Signal {
                    fence: FENCE_DONE,
                    value: 1,
                },
            )
            .unwrap();

        // Only DIRECT can execute initially; COMPUTE and COPY are blocked on fences.
        let t1 = schedule.next(|_, _| true).unwrap();
        assert_eq!(t1.queue, DIRECT);
        assert_eq!(t1.operation, Operation::Execute { list: 1, cookie: 1 });
        schedule.finish(t1, true).unwrap();

        // While DIRECT's Vulkan work is still pending, Signal(FENCE_DC, 1) cannot run.
        assert!(schedule.next(|q, _| q != DIRECT).is_none());

        // Once DIRECT's Vulkan timeline completes, Signal(FENCE_DC, 1) runs and immediately unblocks COMPUTE.
        let t2 = schedule.next(|_, _| true).unwrap();
        assert_eq!(t2.queue, DIRECT);
        assert_eq!(
            t2.operation,
            Operation::Signal {
                fence: FENCE_DC,
                value: 1,
            }
        );
        schedule.finish(t2, true).unwrap();
        schedule.observe_fence(FENCE_DC, 1);

        let t3 = schedule.next(|_, _| true).unwrap();
        assert_eq!(t3.queue, COMPUTE);
        assert_eq!(
            t3.operation,
            Operation::Wait {
                fence: FENCE_DC,
                value: 1,
            }
        );
        schedule.finish(t3, true).unwrap();

        let t4 = schedule.next(|_, _| true).unwrap();
        assert_eq!(t4.queue, COMPUTE);
        assert_eq!(t4.operation, Operation::Execute { list: 2, cookie: 2 });
        schedule.finish(t4, true).unwrap();

        let t5 = schedule.next(|_, _| true).unwrap();
        assert_eq!(t5.queue, COMPUTE);
        assert_eq!(
            t5.operation,
            Operation::Signal {
                fence: FENCE_CC,
                value: 1,
            }
        );
        schedule.finish(t5, true).unwrap();
        schedule.observe_fence(FENCE_CC, 1);

        // COPY now unblocks, executes, and signals FENCE_DONE.
        let t6 = schedule.next(|_, _| true).unwrap();
        assert_eq!(t6.queue, COPY);
        assert_eq!(
            t6.operation,
            Operation::Wait {
                fence: FENCE_CC,
                value: 1,
            }
        );
        schedule.finish(t6, true).unwrap();

        let t7 = schedule.next(|_, _| true).unwrap();
        assert_eq!(t7.queue, COPY);
        assert_eq!(t7.operation, Operation::Execute { list: 3, cookie: 3 });
        schedule.finish(t7, true).unwrap();

        let t8 = schedule.next(|_, _| true).unwrap();
        assert_eq!(t8.queue, COPY);
        assert_eq!(
            t8.operation,
            Operation::Signal {
                fence: FENCE_DONE,
                value: 1,
            }
        );
        schedule.finish(t8, true).unwrap();
        assert!(schedule.empty(DIRECT) && schedule.empty(COMPUTE) && schedule.empty(COPY));
    }

    #[test]
    fn shared_nt_fence_external_signal_and_rewind_across_all_three_queues() {
        const DIRECT: u64 = 11;
        const COMPUTE: u64 = 12;
        const COPY: u64 = 13;
        const SHARED_FENCE: u64 = 99;

        let mut schedule = Schedule::new();
        let seq_direct = schedule
            .enqueue(
                DIRECT,
                Operation::Wait {
                    fence: SHARED_FENCE,
                    value: 5,
                },
            )
            .unwrap();
        let seq_compute = schedule
            .enqueue(
                COMPUTE,
                Operation::Wait {
                    fence: SHARED_FENCE,
                    value: 10,
                },
            )
            .unwrap();
        let seq_copy = schedule
            .enqueue(
                COPY,
                Operation::Wait {
                    fence: SHARED_FENCE,
                    value: 5,
                },
            )
            .unwrap();

        // External process signals 5; OS async waiters fire for DIRECT and COPY.
        schedule.observe_wait(seq_direct);
        schedule.observe_wait(seq_copy);
        // External process rewinds shared fence to 2 before pump runs; latched waits stay satisfied.
        schedule.observe_fence(SHARED_FENCE, 2);

        let w1 = schedule.next(|_, _| true).unwrap();
        let w2 = schedule.next(|_, _| true).unwrap();
        assert!(
            (w1.queue == DIRECT && w2.queue == COPY) || (w1.queue == COPY && w2.queue == DIRECT)
        );
        schedule.finish(w1, true).unwrap();
        schedule.finish(w2, true).unwrap();
        // COMPUTE still waits for 10.
        assert!(schedule.next(|_, _| true).is_none());

        schedule.observe_wait(seq_compute);
        let w3 = schedule.next(|_, _| true).unwrap();
        assert_eq!(w3.queue, COMPUTE);
        schedule.finish(w3, true).unwrap();
        assert!(schedule.empty(DIRECT) && schedule.empty(COMPUTE) && schedule.empty(COPY));
    }

    #[test]
    fn cpu_signal_unblocks_matching_thresholds_and_removal_cancels_unsent_signals() {
        const DIRECT: u64 = 21;
        const COMPUTE: u64 = 22;
        const COPY: u64 = 23;
        const FENCE_CPU: u64 = 301;
        const FENCE_LOST: u64 = 302;

        let mut schedule = Schedule::new();
        schedule
            .enqueue(
                DIRECT,
                Operation::Wait {
                    fence: FENCE_CPU,
                    value: 3,
                },
            )
            .unwrap();
        schedule
            .enqueue(
                COMPUTE,
                Operation::Wait {
                    fence: FENCE_CPU,
                    value: 4,
                },
            )
            .unwrap();
        schedule
            .enqueue(
                COPY,
                Operation::Wait {
                    fence: FENCE_CPU,
                    value: 5,
                },
            )
            .unwrap();

        // CPU Fence::Signal(4) unblocks DIRECT (3) and COMPUTE (4), leaving COPY (5) blocked.
        schedule.observe_fence(FENCE_CPU, 4);
        let a = schedule.next(|_, _| true).unwrap();
        let b = schedule.next(|_, _| true).unwrap();
        assert!((a.queue == DIRECT && b.queue == COMPUTE) || (a.queue == COMPUTE && b.queue == DIRECT));
        schedule.finish(a, true).unwrap();
        schedule.finish(b, true).unwrap();
        assert!(schedule.next(|_, _| true).is_none());

        // Queue a signal behind an execute on DIRECT and a wait on COMPUTE, then simulate removal.
        schedule
            .enqueue(
                DIRECT,
                Operation::Signal {
                    fence: FENCE_LOST,
                    value: 1,
                },
            )
            .unwrap();
        schedule
            .enqueue(
                COMPUTE,
                Operation::Wait {
                    fence: FENCE_LOST,
                    value: 1,
                },
            )
            .unwrap();
        // Cancel unsent signal on DIRECT due to device removal: FENCE_LOST must not advance.
        let canceled = schedule.cancel_head(DIRECT).unwrap().unwrap();
        assert_eq!(
            canceled.operation,
            Operation::Signal {
                fence: FENCE_LOST,
                value: 1,
            }
        );
        assert!(schedule.next(|_, _| true).is_none());
    }
}
