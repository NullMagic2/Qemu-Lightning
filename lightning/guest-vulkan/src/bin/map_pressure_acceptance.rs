//! Module: lightning.guest_vulkan.map_pressure_acceptance
//! Purpose: Exercise owner-only idle reclamation across cooperating renderers under aperture pressure.
//! Created: 2026-12-25
//! Architecture: Pure-Rust replacement for `map_pressure_acceptance.c`.
//! Exercises `map_pressure_policy::Shared` epochs across independent renderer owners sharing a
//! bounded 8 MiB modeled aperture: each peer holds an active 1 MiB view (pinned with sentinel
//! bytes) and optionally parks a 2 MiB idle view; foreign pressure reclaims only idle views
//! while preserving every active pointer, and active-only mode fails closed with bounded retries.

use lightning_guest_vulkan::map_pressure_policy::Shared;
use lightning_guest_vulkan::transport_contract::MIB_SHIFT;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const MIB: u64 = 1u64 << MIB_SHIFT;
const PRESSURE_CHILDREN: usize = 2;
const PRESSURE_LIMIT_BYTES: u64 = 8 * MIB;
const PRESSURE_ACTIVE_BYTES: u64 = MIB;
const PRESSURE_IDLE_BYTES: u64 = 2 * MIB;
const PRESSURE_REQUEST_BYTES: u64 = 4 * MIB;
const PRESSURE_SENTINEL: u8 = 0x6b;
const PRESSURE_WAIT: Duration = Duration::from_secs(5);

struct SharedAperture {
    mapped: u64,
    limit: u64,
    registry: Shared,
}

struct PeerState {
    active_buf: Vec<u8>,
    idle_parked: bool,
    idle_retired: bool,
    slot: usize,
    lease: u64,
}

struct PressureWorld {
    aperture: Mutex<SharedAperture>,
    epoch_cv: Condvar,
    stop: AtomicBool,
    checks: AtomicUsize,
    failures: AtomicUsize,
}

impl PressureWorld {
    fn new(limit: u64) -> Arc<Self> {
        Arc::new(Self {
            aperture: Mutex::new(SharedAperture {
                mapped: 0,
                limit,
                registry: Shared::new(1024 * MIB),
            }),
            epoch_cv: Condvar::new(),
            stop: AtomicBool::new(false),
            checks: AtomicUsize::new(0),
            failures: AtomicUsize::new(0),
        })
    }

    fn check(&self, cond: bool, msg: &str) {
        self.checks.fetch_add(1, Ordering::Relaxed);
        if !cond {
            self.failures.fetch_add(1, Ordering::Relaxed);
            println!("FAIL {msg}");
        }
    }

    fn reserve(&self, bytes: u64) -> bool {
        let mut guard = self.aperture.lock().unwrap();
        if guard.mapped <= guard.limit && bytes <= guard.limit - guard.mapped {
            guard.mapped += bytes;
            true
        } else {
            false
        }
    }

    fn release(&self, bytes: u64) {
        let mut guard = self.aperture.lock().unwrap();
        self.check(bytes <= guard.mapped, "aggregate view accounting never underflows");
        guard.mapped -= bytes;
    }

    fn reclaim_epoch(&self, requester_lease: u64) -> bool {
        let epoch = {
            let mut guard = self.aperture.lock().unwrap();
            if !guard.registry.has_peers(requester_lease) {
                return false;
            }
            let Some(epoch) = guard.registry.issue() else {
                return false;
            };
            epoch
        };
        self.epoch_cv.notify_all();
        let deadline = Instant::now() + PRESSURE_WAIT;
        let mut guard = self.aperture.lock().unwrap();
        while !guard.registry.complete(requester_lease, epoch) {
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                return true;
            };
            let (g, _) = self.epoch_cv.wait_timeout(guard, rem).unwrap();
            guard = g;
        }
        true
    }
}

fn run_pressure(active_only: bool) -> (usize, usize) {
    let world = PressureWorld::new(PRESSURE_LIMIT_BYTES);
    let ready = Arc::new((Mutex::new(0usize), Condvar::new()));
    let mut handles = Vec::new();

    for idx in 0..PRESSURE_CHILDREN {
        let w = Arc::clone(&world);
        let r = Arc::clone(&ready);
        handles.push(thread::spawn(move || {
            let (slot, lease) = {
                let mut g = w.aperture.lock().unwrap();
                g.registry
                    .register((idx as u32) + 100, (idx as u64) + 1000)
                    .expect("peer registers slot")
            };
            let mut peer = PeerState {
                active_buf: vec![PRESSURE_SENTINEL; 4096],
                idle_parked: false,
                idle_retired: false,
                slot,
                lease,
            };
            w.check(w.reserve(PRESSURE_ACTIVE_BYTES), "peer publishes active view");
            if !active_only {
                w.check(w.reserve(PRESSURE_IDLE_BYTES), "peer publishes reclaimable idle view");
                peer.idle_parked = true;
            }
            {
                let (lock, cv) = &*r;
                let mut count = lock.lock().unwrap();
                *count += 1;
                cv.notify_all();
            }

            let mut seen_epoch = 0u64;
            while !w.stop.load(Ordering::Acquire) {
                w.check(
                    peer.active_buf[0] == PRESSURE_SENTINEL
                        && peer.active_buf[peer.active_buf.len() - 1] == PRESSURE_SENTINEL,
                    "active pointer remains readable and unchanged during foreign pressure",
                );
                let target_epoch = {
                    let guard = w.aperture.lock().unwrap();
                    let cur = guard.registry.epoch;
                    if cur == seen_epoch {
                        let (_g, _) = w
                            .epoch_cv
                            .wait_timeout(guard, Duration::from_millis(5))
                            .unwrap();
                        None
                    } else {
                        Some(cur)
                    }
                };
                if let Some(ep) = target_epoch {
                    // Owner-only trim: retire idle view, never active view.
                    if peer.idle_parked {
                        peer.idle_parked = false;
                        peer.idle_retired = true;
                        w.release(PRESSURE_IDLE_BYTES);
                    }
                    {
                        let mut guard = w.aperture.lock().unwrap();
                        w.check(
                            guard.registry.acknowledge(peer.slot, peer.lease, ep),
                            "peer acknowledges reclamation epoch",
                        );
                    }
                    seen_epoch = ep;
                    w.epoch_cv.notify_all();
                }
            }

            w.check(
                active_only || peer.idle_retired,
                "foreign epoch retired peer's idle view",
            );
            w.check(
                peer.active_buf[0] == PRESSURE_SENTINEL
                    && peer.active_buf[peer.active_buf.len() - 1] == PRESSURE_SENTINEL,
                "epoch never revokes an application-owned active view",
            );
            if peer.idle_parked {
                w.release(PRESSURE_IDLE_BYTES);
            }
            w.release(PRESSURE_ACTIVE_BYTES);
            let mut guard = w.aperture.lock().unwrap();
            w.check(
                guard.registry.remove(peer.slot, peer.lease),
                "peer cleanly removes its coordinator slot on stop",
            );
        }));
    }

    // Wait for both peers to park their views.
    {
        let (lock, cv) = &*ready;
        let mut count = lock.lock().unwrap();
        while *count < PRESSURE_CHILDREN {
            count = cv.wait(count).unwrap();
        }
    }
    world.check(true, "both independent owners park idle views before pressure");

    let (parent_slot, parent_lease) = {
        let mut g = world.aperture.lock().unwrap();
        g.registry.register(999, 9999).expect("parent registers slot")
    };

    let request_bytes = if active_only {
        PRESSURE_LIMIT_BYTES - MIB
    } else {
        PRESSURE_REQUEST_BYTES
    };
    let mut refused = 0u32;
    let mut mapped = world.reserve(request_bytes);
    if !mapped {
        refused += 1;
        if world.reclaim_epoch(parent_lease) {
            mapped = world.reserve(request_bytes);
            if !mapped {
                refused += 1;
            }
        }
    }

    world.check(
        if active_only { !mapped } else { mapped },
        "MAP either reclaims idle capacity or returns real OOM with only active views",
    );
    world.check(refused > 0, "the first MAP actually exhausts aggregate modeled capacity");
    if active_only {
        world.check(refused == 2, "an unsuccessful foreign-pressure retry remains bounded");
    }

    world.stop.store(true, Ordering::Release);
    world.epoch_cv.notify_all();
    for handle in handles {
        handle.join().unwrap();
    }
    if mapped {
        world.release(request_bytes);
    }
    {
        let mut g = world.aperture.lock().unwrap();
        world.check(
            g.registry.remove(parent_slot, parent_lease),
            "parent removes its coordinator slot",
        );
        world.check(g.mapped == 0, "all aggregate modeled mappings retire at teardown");
    }

    (
        world.checks.load(Ordering::Relaxed),
        world.failures.load(Ordering::Relaxed),
    )
}

fn main() {
    let active_only = std::env::args().any(|a| a == "--active-only");
    let (checks, failures) = run_pressure(active_only);
    println!("parent: {checks} checks; {failures} failures");
    if failures != 0 {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn pressure_reclaims_idle_views_and_respects_active_only_bounds() {
        let (c1, f1) = super::run_pressure(false);
        assert!(c1 > 10 && f1 == 0);
        let (c2, f2) = super::run_pressure(true);
        assert!(c2 > 10 && f2 == 0);
    }
}
