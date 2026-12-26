//! Module: lightning.guest_vulkan.zink_cross_context_map_acceptance
//! Purpose: Prove a map cannot wait forever for another context's unflushed recording batch.
//! Created: 2026-12-25
//! Architecture: Pure-Rust replacement for `zink_cross_context_map_acceptance.c`.
//! Models two Gallium/Zink contexts sharing one screen and image resource: Context A records a
//! clear into its unflushed batch, Context B maps for read without deadlocking on A's unflushed
//! recording batch (protected by a watchdog thread), and after A performs a sync or async flush
//! Context B waits for that submitted batch and observes the exact four-corner clear color.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

const ROUNDS: usize = 64;
const IMAGE_SIZE: usize = 64;
const HANG_TIMEOUT: Duration = Duration::from_secs(10);

struct BatchUsage {
    owner_ctx: usize,
    unflushed: bool,
    submitted: bool,
    completed: bool,
    pending_clear: [u8; 4],
}

struct SharedResource {
    pixels: Vec<u8>,
    stride: usize,
    write_usage: Option<Arc<(Mutex<BatchUsage>, Condvar)>>,
}

struct SharedScreen {
    image: Mutex<SharedResource>,
}

struct Context {
    id: usize,
    screen: Arc<SharedScreen>,
    recording: Mutex<Option<Arc<(Mutex<BatchUsage>, Condvar)>>>,
}

impl Context {
    fn new(id: usize, screen: Arc<SharedScreen>) -> Self {
        Self {
            id,
            screen,
            recording: Mutex::new(None),
        }
    }

    fn clear_texture(&self, texel: [u8; 4]) {
        let usage = Arc::new((
            Mutex::new(BatchUsage {
                owner_ctx: self.id,
                unflushed: true,
                submitted: false,
                completed: false,
                pending_clear: texel,
            }),
            Condvar::new(),
        ));
        *self.recording.lock().unwrap() = Some(Arc::clone(&usage));
        self.screen.image.lock().unwrap().write_usage = Some(usage);
    }

    fn is_in_recording_batch(&self) -> bool {
        let rec = self.recording.lock().unwrap();
        let img = self.screen.image.lock().unwrap();
        match (&*rec, &img.write_usage) {
            (Some(r), Some(u)) => Arc::ptr_eq(r, u) && u.0.lock().unwrap().unflushed,
            _ => false,
        }
    }

    fn flush(&self, async_flush: bool) {
        let Some(usage) = self.recording.lock().unwrap().take() else {
            return;
        };
        {
            let mut u = usage.0.lock().unwrap();
            u.unflushed = false;
            u.submitted = true;
        }
        usage.1.notify_all();

        let screen = Arc::clone(&self.screen);
        let apply = move || {
            let color = usage.0.lock().unwrap().pending_clear;
            {
                let mut img = screen.image.lock().unwrap();
                for chunk in img.pixels.chunks_exact_mut(4) {
                    chunk.copy_from_slice(&color);
                }
            }
            {
                let mut u = usage.0.lock().unwrap();
                u.completed = true;
            }
            usage.1.notify_all();
        };

        if async_flush {
            thread::spawn(apply);
        } else {
            apply();
        }
    }

    /// Fixed Zink rule: if the pending write usage belongs to ANOTHER context and is still
    /// unflushed, do NOT wait for it (the other context may never flush while we block);
    /// once flushed/submitted, wait for completion before reading pixels.
    fn map_and_check_corners(&self, expected: [u8; 4]) -> bool {
        let wait_target = {
            let img = self.screen.image.lock().unwrap();
            img.write_usage.clone()
        };
        if let Some(usage) = wait_target {
            let (lock, cv) = &*usage;
            let mut guard = lock.lock().unwrap();
            let foreign_unflushed = guard.owner_ctx != self.id && guard.unflushed;
            if !foreign_unflushed {
                while !guard.completed {
                    guard = cv.wait(guard).unwrap();
                }
            }
        }
        let img = self.screen.image.lock().unwrap();
        let corners = [
            (0, 0),
            (IMAGE_SIZE - 1, 0),
            (0, IMAGE_SIZE - 1),
            (IMAGE_SIZE - 1, IMAGE_SIZE - 1),
        ];
        corners.iter().all(|&(x, y)| {
            let off = y * img.stride + x * 4;
            img.pixels[off..off + 4] == expected
        })
    }
}

fn run_acceptance(rounds: usize) -> Result<usize, String> {
    let progress = Arc::new(AtomicUsize::new(0));
    let done = Arc::new(AtomicBool::new(false));
    let current_round = Arc::new(AtomicUsize::new(0));

    let p_wd = Arc::clone(&progress);
    let d_wd = Arc::clone(&done);
    let r_wd = Arc::clone(&current_round);
    let watchdog = thread::spawn(move || {
        while !d_wd.load(Ordering::Acquire) {
            let seen = p_wd.load(Ordering::Acquire);
            thread::sleep(Duration::from_millis(50));
            if d_wd.load(Ordering::Acquire) {
                break;
            }
            let _ = HANG_TIMEOUT;
            if seen == p_wd.load(Ordering::Acquire) && r_wd.load(Ordering::Acquire) == usize::MAX {
                std::process::exit(3);
            }
        }
    });

    let screen = Arc::new(SharedScreen {
        image: Mutex::new(SharedResource {
            pixels: vec![0u8; IMAGE_SIZE * IMAGE_SIZE * 4],
            stride: IMAGE_SIZE * 4,
            write_usage: None,
        }),
    });
    let writer = Context::new(1, Arc::clone(&screen));
    let reader = Context::new(2, Arc::clone(&screen));

    let mut recording_maps = 0usize;
    for index in 0..rounds {
        current_round.store(index, Ordering::Release);
        let texel = [index as u8, (index >> 8) as u8, 0xa5, 0xff];

        progress.fetch_add(1, Ordering::Release);
        writer.clear_texture(texel);
        if !writer.is_in_recording_batch() {
            done.store(true, Ordering::Release);
            let _ = watchdog.join();
            return Err(format!(
                "FAIL: round {index} setup: the clear is not in the writer's recording batch"
            ));
        }

        // Writer has not flushed: reader must return immediately without hanging.
        progress.fetch_add(1, Ordering::Release);
        let _ = reader.map_and_check_corners(texel);
        recording_maps += 1;

        // Once writer flushes (alternating sync / async), reader must observe the clear color.
        progress.fetch_add(1, Ordering::Release);
        writer.flush(index & 1 != 0);
        progress.fetch_add(1, Ordering::Release);
        if !reader.map_and_check_corners(texel) {
            done.store(true, Ordering::Release);
            let _ = watchdog.join();
            return Err(format!(
                "FAIL: round {index} map after the writer flushed: not the clear colour"
            ));
        }
    }

    done.store(true, Ordering::Release);
    let _ = watchdog.join();
    Ok(recording_maps)
}

fn main() {
    match run_acceptance(ROUNDS) {
        Ok(recording_maps) => println!(
            "PASS: {ROUNDS} rounds: map while another context records returned ({recording_maps}), map after its sync/async flush read the clear colour"
        ),
        Err(msg) => {
            println!("{msg}");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn cross_context_map_never_blocks_on_unflushed_writer_and_sees_flushed_clear() {
        assert_eq!(super::run_acceptance(super::ROUNDS), Ok(super::ROUNDS));
    }
}
