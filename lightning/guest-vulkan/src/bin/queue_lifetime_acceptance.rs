//! Module: lightning.guest_vulkan.queue_lifetime_acceptance
//! Purpose: Exercise concurrent worker-queue drains through shared barrier synchronization.
//! Created: 2026-12-25
//! Architecture: Pure-Rust replacement for `queue_lifetime_acceptance.c`.
//! Models Mesa `util_queue` empty-drain finish barriers across 8 workers and 1024 rounds,
//! verifying every worker leaves each shared finish barrier without deadlock or lost wakeup.

use std::collections::VecDeque;
use std::sync::{Arc, Barrier, Condvar, Mutex};
use std::thread;

const QUEUE_WORKERS: usize = 8;
const QUEUE_CAPACITY: usize = 16;
const DRAIN_ROUNDS: usize = 1024;

struct QueueJob {
    barrier: Arc<Barrier>,
}

struct QueueState {
    jobs: VecDeque<QueueJob>,
    shutdown: bool,
}

struct WorkerQueue {
    state: Arc<(Mutex<QueueState>, Condvar)>,
    workers: Vec<thread::JoinHandle<()>>,
}

impl WorkerQueue {
    fn new(capacity: usize, num_workers: usize) -> Self {
        let state = Arc::new((
            Mutex::new(QueueState {
                jobs: VecDeque::with_capacity(capacity),
                shutdown: false,
            }),
            Condvar::new(),
        ));
        let mut workers = Vec::with_capacity(num_workers);
        for _ in 0..num_workers {
            let shared = Arc::clone(&state);
            workers.push(thread::spawn(move || loop {
                let job = {
                    let (lock, cv) = &*shared;
                    let mut guard = lock.lock().unwrap();
                    while guard.jobs.is_empty() && !guard.shutdown {
                        guard = cv.wait(guard).unwrap();
                    }
                    if let Some(job) = guard.jobs.pop_front() {
                        job
                    } else {
                        return;
                    }
                };
                job.barrier.wait();
            }));
        }
        Self { state, workers }
    }

    fn num_threads(&self) -> usize {
        self.workers.len()
    }

    fn finish(&self) {
        let barrier = Arc::new(Barrier::new(self.workers.len() + 1));
        {
            let (lock, cv) = &*self.state;
            let mut guard = lock.lock().unwrap();
            for _ in 0..self.workers.len() {
                guard.jobs.push_back(QueueJob {
                    barrier: Arc::clone(&barrier),
                });
            }
            cv.notify_all();
        }
        barrier.wait();
    }

    fn destroy(mut self) {
        {
            let (lock, cv) = &*self.state;
            let mut guard = lock.lock().unwrap();
            guard.shutdown = true;
            cv.notify_all();
        }
        for handle in self.workers.drain(..) {
            handle.join().unwrap();
        }
    }
}

fn run_acceptance(workers: usize, rounds: usize) -> Result<(), i32> {
    let queue = WorkerQueue::new(QUEUE_CAPACITY, workers);
    if queue.num_threads() != workers {
        queue.destroy();
        return Err(2);
    }
    for _ in 0..rounds {
        queue.finish();
    }
    queue.destroy();
    Ok(())
}

fn main() {
    match run_acceptance(QUEUE_WORKERS, DRAIN_ROUNDS) {
        Ok(()) => println!("PASS: {DRAIN_ROUNDS} queue drains with {QUEUE_WORKERS} workers"),
        Err(code) => std::process::exit(code),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn concurrent_queue_drains_complete_without_barrier_deadlock() {
        assert_eq!(super::run_acceptance(super::QUEUE_WORKERS, 128), Ok(()));
    }
}
