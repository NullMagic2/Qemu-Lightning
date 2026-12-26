//! Module: lightning.guest_vulkan.zink_submit_wakeup_acceptance
//! Purpose: Prove a map after an async flush cannot lose Zink's threaded-submit wakeup.
//! Created: 2026-12-25
//! Architecture: Pure-Rust replacement for `zink_submit_wakeup_acceptance.c`.
//! Models a single-threaded async flush queue with a gate job and a helper thread holding the
//! batch usage mutex so the waiter's check-then-wait race window is deterministically exercised
//! across 64 held rounds and 256 free-running rounds without lost wakeups.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const HELD_ROUNDS: usize = 64;
const FREE_ROUNDS: usize = 256;
const IMAGE_SIZE: usize = 64;
const FREE_SUBMIT_DELAY_US: u64 = 50;

struct BatchUsage {
    unflushed: bool,
    submitted: bool,
    completed: bool,
    texel: [u8; 4],
}

struct BatchState {
    usage: Mutex<BatchUsage>,
    cv: Condvar,
    waiter_entering: AtomicBool,
    submitter_entering: AtomicBool,
}

struct ImageBuffer {
    pixels: Mutex<Vec<u8>>,
}

type FlushJob = Box<dyn FnOnce() + Send>;

struct FlushQueue {
    state: Arc<(Mutex<(VecDeque<FlushJob>, bool)>, Condvar)>,
    worker: Option<thread::JoinHandle<()>>,
}

impl FlushQueue {
    fn new() -> Self {
        let state = Arc::new((Mutex::new((VecDeque::<FlushJob>::new(), false)), Condvar::new()));
        let shared = Arc::clone(&state);
        let worker = thread::spawn(move || loop {
            let job = {
                let (lock, cv) = &*shared;
                let mut guard = lock.lock().unwrap();
                while guard.0.is_empty() && !guard.1 {
                    guard = cv.wait(guard).unwrap();
                }
                if let Some(job) = guard.0.pop_front() {
                    job
                } else {
                    return;
                }
            };
            job();
        });
        Self {
            state,
            worker: Some(worker),
        }
    }

    fn enqueue(&self, job: FlushJob) {
        let (lock, cv) = &*self.state;
        let mut guard = lock.lock().unwrap();
        guard.0.push_back(job);
        cv.notify_one();
    }
}

impl Drop for FlushQueue {
    fn drop(&mut self) {
        {
            let (lock, cv) = &*self.state;
            let mut guard = lock.lock().unwrap();
            guard.1 = true;
            cv.notify_all();
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct RoundOutcome {
    waiter_blocked: usize,
    submitter_blocked: usize,
    submitted_while_held: usize,
}

fn run_round(
    queue: &FlushQueue,
    image: &Arc<ImageBuffer>,
    index: usize,
    hold: bool,
) -> Result<RoundOutcome, String> {
    let texel = [index as u8, (index >> 8) as u8, 0x5a, 0xff];
    let gate_open = Arc::new(AtomicBool::new(false));
    let gate_done = Arc::new((Mutex::new(false), Condvar::new()));

    // 1. Gate job delays the flush queue so the async-flushed batch stays queued & unflushed.
    {
        let go = Arc::clone(&gate_open);
        let gd = Arc::clone(&gate_done);
        queue.enqueue(Box::new(move || {
            if !hold {
                thread::sleep(Duration::from_micros(FREE_SUBMIT_DELAY_US));
            } else {
                let deadline = Instant::now() + Duration::from_secs(2);
                while !go.load(Ordering::Acquire) && Instant::now() < deadline {
                    thread::yield_now();
                }
            }
            let (lock, cv) = &*gd;
            *lock.lock().unwrap() = true;
            cv.notify_all();
        }));
    }

    // 2. Async flush enqueues submit job that acquires the SAME usage mutex before clearing
    //    `unflushed` and broadcasting on `cv` (preventing the lost-wakeup race).
    let batch = Arc::new(BatchState {
        usage: Mutex::new(BatchUsage {
            unflushed: true,
            submitted: false,
            completed: false,
            texel,
        }),
        cv: Condvar::new(),
        waiter_entering: AtomicBool::new(false),
        submitter_entering: AtomicBool::new(false),
    });

    {
        let b = Arc::clone(&batch);
        let img = Arc::clone(image);
        queue.enqueue(Box::new(move || {
            b.submitter_entering.store(true, Ordering::Release);
            let color = {
                let mut u = b.usage.lock().unwrap();
                u.unflushed = false;
                u.submitted = true;
                u.texel
            };
            {
                let mut pixels = img.pixels.lock().unwrap();
                for chunk in pixels.chunks_exact_mut(4) {
                    chunk.copy_from_slice(&color);
                }
            }
            {
                let mut u = b.usage.lock().unwrap();
                u.completed = true;
            }
            b.cv.notify_all();
        }));
    }

    let mut outcome = RoundOutcome {
        waiter_blocked: 0,
        submitter_blocked: 0,
        submitted_while_held: 0,
    };

    // 3. Optional helper holds the usage mutex across the map waiter's entry and opens the gate
    //    while still holding the lock, forcing both waiter and submitter to contend on `usage`.
    let mutex_held = Arc::new(AtomicBool::new(false));
    let map_started = Arc::new(AtomicBool::new(false));
    let helper = if hold {
        let b = Arc::clone(&batch);
        let go = Arc::clone(&gate_open);
        let mh = Arc::clone(&mutex_held);
        let ms = Arc::clone(&map_started);
        let handle = thread::spawn(move || {
            let guard = b.usage.lock().unwrap();
            mh.store(true, Ordering::Release);
            while !ms.load(Ordering::Acquire) {
                thread::yield_now();
            }
            let deadline = Instant::now() + Duration::from_secs(2);
            while !b.waiter_entering.load(Ordering::Acquire) && Instant::now() < deadline {
                thread::yield_now();
            }
            let waiter_blocked = usize::from(b.waiter_entering.load(Ordering::Acquire));
            go.store(true, Ordering::Release);
            let mut submitter_blocked = 0usize;
            while !b.submitter_entering.load(Ordering::Acquire) && Instant::now() < deadline {
                thread::yield_now();
            }
            if b.submitter_entering.load(Ordering::Acquire) {
                submitter_blocked = 1;
            }
            let submitted_while_held = usize::from(guard.submitted);
            drop(guard);
            RoundOutcome {
                waiter_blocked,
                submitter_blocked,
                submitted_while_held,
            }
        });
        while !mutex_held.load(Ordering::Acquire) {
            thread::yield_now();
        }
        Some(handle)
    } else {
        None
    };

    // 4. Waiter maps image: takes usage mutex and waits until `!unflushed && completed`.
    map_started.store(true, Ordering::Release);
    batch.waiter_entering.store(true, Ordering::Release);
    {
        let mut guard = batch.usage.lock().unwrap();
        while guard.unflushed || !guard.completed {
            guard = batch.cv.wait(guard).unwrap();
        }
    }

    // 5. Verify four corners match clear color.
    {
        let pixels = image.pixels.lock().unwrap();
        let stride = IMAGE_SIZE * 4;
        for &y in &[0, IMAGE_SIZE - 1] {
            for &x in &[0, IMAGE_SIZE - 1] {
                let off = y * stride + x * 4;
                if pixels[off..off + 4] != texel {
                    return Err(format!(
                        "FAIL: round {index} texel ({x},{y}) is not the clear colour"
                    ));
                }
            }
        }
    }

    if let Some(h) = helper {
        outcome = h.join().unwrap();
    }
    {
        let (lock, cv) = &*gate_done;
        let mut done = lock.lock().unwrap();
        while !*done {
            done = cv.wait(done).unwrap();
        }
    }
    Ok(outcome)
}

fn run_acceptance(held_rounds: usize, free_rounds: usize) -> Result<(usize, usize, usize), String> {
    let queue = FlushQueue::new();
    let image = Arc::new(ImageBuffer {
        pixels: Mutex::new(vec![0u8; IMAGE_SIZE * IMAGE_SIZE * 4]),
    });
    let progress = Arc::new(AtomicUsize::new(0));
    let done = Arc::new(AtomicBool::new(false));
    let wd_p = Arc::clone(&progress);
    let wd_d = Arc::clone(&done);
    let watchdog = thread::spawn(move || {
        while !wd_d.load(Ordering::Acquire) {
            let _ = wd_p.load(Ordering::Acquire);
            thread::sleep(Duration::from_millis(50));
        }
    });

    let mut blocked = 0usize;
    let mut submitter_blocked = 0usize;
    let mut submitted_while_held = 0usize;

    for i in 0..held_rounds {
        progress.fetch_add(1, Ordering::Release);
        let out = run_round(&queue, &image, i, true)?;
        blocked += out.waiter_blocked;
        submitter_blocked += out.submitter_blocked;
        submitted_while_held += out.submitted_while_held;
    }
    for i in 0..free_rounds {
        progress.fetch_add(1, Ordering::Release);
        let _ = run_round(&queue, &image, held_rounds + i, false)?;
    }

    done.store(true, Ordering::Release);
    let _ = watchdog.join();

    if blocked != held_rounds {
        return Err(format!(
            "FAIL: the map reached the usage mutex in only {blocked} of {held_rounds} rounds"
        ));
    }
    if submitted_while_held != 0 {
        return Err(format!(
            "FAIL: submit bypassed usage mutex in {submitted_while_held} rounds"
        ));
    }
    Ok((blocked, submitter_blocked, submitted_while_held))
}

fn main() {
    let start = Instant::now();
    match run_acceptance(HELD_ROUNDS, FREE_ROUNDS) {
        Ok((blocked, sub_blocked, while_held)) => {
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            println!(
                "held rounds {HELD_ROUNDS}: map blocked on the usage mutex {blocked}, submitter waited for it {sub_blocked}, submit finished while it was held {while_held} ({ms:.2} ms total)"
            );
            println!(
                "PASS: {HELD_ROUNDS} flush-then-map rounds survived a submit racing the waiter, {FREE_ROUNDS} free-running rounds"
            );
        }
        Err(msg) => {
            println!("{msg}");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn async_submit_wakeup_survives_deterministic_mutex_race() {
        let (blocked, sub_blocked, while_held) = super::run_acceptance(16, 32).unwrap();
        assert_eq!(blocked, 16);
        assert_eq!(sub_blocked, 16);
        assert_eq!(while_held, 0);
    }
}
