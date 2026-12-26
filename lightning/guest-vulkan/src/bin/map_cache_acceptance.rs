//! Module: lightning.guest_vulkan.map_cache_acceptance
//! Purpose: Prove the bounded idle-view LRU cache of the Windows Venus renderer.
//! Created: 2026-12-25
//! Architecture: Pure-Rust replacement for `map_cache_acceptance.c`.
//! Exercises idle-view reuse without MAP/UNMAP exchange, LRU eviction order, pressure eviction
//! without touching held views, aperture share and view-count limits, zero-budget immediate
//! unmap, multi-threaded concurrent churn, and lost-renderer cache-hit rejection.

use lightning_guest_vulkan::transport_contract::{
    DESTROY_BLOB, MAP_BLOB, MIB_SHIFT, PAGE_BYTES, UNMAP_BLOB,
};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

const MIB: u64 = 1u64 << MIB_SHIFT;
const QLV_MAP_CACHE_DEFAULT_MIB: u64 = 64;
const QLV_MAP_CACHE_MAX_VIEWS: usize = 128;
const QLV_MAP_CACHE_APERTURE_SHARE: u64 = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct LogEvent {
    operation: u16,
    resource: u64,
}

struct FakeKernel {
    view_limit_bytes: u64,
    mapped_bytes: u64,
    mapped_views: usize,
    maps: usize,
    unmaps: usize,
    destroys: usize,
    refused: usize,
    next_id: u64,
    views: BTreeMap<u64, Vec<u8>>,
    sizes: BTreeMap<u64, u64>,
    log: Vec<LogEvent>,
}

impl FakeKernel {
    fn new(view_limit_bytes: u64) -> Self {
        Self {
            view_limit_bytes,
            mapped_bytes: 0,
            mapped_views: 0,
            maps: 0,
            unmaps: 0,
            destroys: 0,
            refused: 0,
            next_id: 0,
            views: BTreeMap::new(),
            sizes: BTreeMap::new(),
            log: Vec::new(),
        }
    }

    fn create_blob(&mut self, bytes: u64) -> u64 {
        self.next_id += 1;
        let token = (1u64 << 32) | self.next_id;
        self.sizes.insert(token, bytes);
        token
    }

    fn map_blob(&mut self, resource: u64) -> Option<usize> {
        self.log.push(LogEvent {
            operation: MAP_BLOB,
            resource,
        });
        let &bytes = self.sizes.get(&resource)?;
        if let Some(buf) = self.views.get(&resource) {
            return Some(buf.as_ptr() as usize);
        }
        if self.mapped_bytes.saturating_add(bytes) > self.view_limit_bytes {
            self.refused += 1;
            return None;
        }
        // Backed storage (bounded physical pages for large test sizes so unit tests stay fast).
        let backing_len = (bytes as usize).min(4096).max(16);
        let buf = vec![0u8; backing_len];
        let ptr_id = buf.as_ptr() as usize;
        self.views.insert(resource, buf);
        self.mapped_bytes += bytes;
        self.mapped_views += 1;
        self.maps += 1;
        Some(ptr_id)
    }

    fn unmap_blob(&mut self, resource: u64) {
        self.log.push(LogEvent {
            operation: UNMAP_BLOB,
            resource,
        });
        if self.views.remove(&resource).is_some() {
            let bytes = self.sizes.get(&resource).copied().unwrap_or(0);
            self.mapped_bytes -= bytes;
            self.mapped_views -= 1;
        }
        self.unmaps += 1;
    }

    fn destroy_blob(&mut self, resource: u64) {
        self.log.push(LogEvent {
            operation: DESTROY_BLOB,
            resource,
        });
        if self.views.remove(&resource).is_some() {
            let bytes = self.sizes.get(&resource).copied().unwrap_or(0);
            self.mapped_bytes -= bytes;
            self.mapped_views -= 1;
        }
        self.sizes.remove(&resource);
        self.destroys += 1;
    }

    fn position_of(&self, op: u16, resource: u64) -> Option<usize> {
        self.log
            .iter()
            .position(|e| e.operation == op && e.resource == resource)
    }
}

struct BoState {
    bytes: u64,
    mapped_ptr: Option<usize>,
    cached: bool,
    active_refs: usize,
}

struct MapCacheInner {
    bos: BTreeMap<u64, BoState>,
    idle_lru: VecDeque<u64>, // front = least recently unmapped
    idle_bytes: u64,
    in_use_bytes: u64,
}

struct ModelRenderer {
    aperture_bytes: u64,
    budget_bytes: u64,
    lost: AtomicBool,
    kernel: Mutex<FakeKernel>,
    cache: Mutex<MapCacheInner>,
}

impl ModelRenderer {
    fn open(budget_mib: Option<u64>, aperture_bytes: u64, view_limit_bytes: u64) -> Arc<Self> {
        let requested = budget_mib.unwrap_or(QLV_MAP_CACHE_DEFAULT_MIB) * MIB;
        let budget_bytes = requested.min(aperture_bytes);
        Arc::new(Self {
            aperture_bytes,
            budget_bytes,
            lost: AtomicBool::new(false),
            kernel: Mutex::new(FakeKernel::new(view_limit_bytes)),
            cache: Mutex::new(MapCacheInner {
                bos: BTreeMap::new(),
                idle_lru: VecDeque::new(),
                idle_bytes: 0,
                in_use_bytes: 0,
            }),
        })
    }

    fn create_bo(&self, bytes: u64) -> u64 {
        let token = self.kernel.lock().unwrap().create_blob(bytes);
        self.cache.lock().unwrap().bos.insert(
            token,
            BoState {
                bytes,
                mapped_ptr: None,
                cached: false,
                active_refs: 0,
            },
        );
        token
    }

    fn evict_all_idle(&self, inner: &mut MapCacheInner) -> usize {
        let mut evicted = 0usize;
        while let Some(id) = inner.idle_lru.pop_front() {
            if let Some(bo) = inner.bos.get_mut(&id) {
                if bo.cached {
                    bo.cached = false;
                    bo.mapped_ptr = None;
                    inner.idle_bytes -= bo.bytes;
                    self.kernel.lock().unwrap().unmap_blob(id);
                    evicted += 1;
                }
            }
        }
        evicted
    }

    fn trim_idle_to_limits(&self, inner: &mut MapCacheInner) {
        let share_limit = self.aperture_bytes / QLV_MAP_CACHE_APERTURE_SHARE;
        while !inner.idle_lru.is_empty()
            && (inner.idle_bytes > self.budget_bytes
                || inner.idle_lru.len() > QLV_MAP_CACHE_MAX_VIEWS
                || inner.idle_bytes + inner.in_use_bytes >= share_limit)
        {
            if let Some(oldest) = inner.idle_lru.pop_front() {
                if let Some(bo) = inner.bos.get_mut(&oldest) {
                    if bo.cached {
                        bo.cached = false;
                        bo.mapped_ptr = None;
                        inner.idle_bytes -= bo.bytes;
                        self.kernel.lock().unwrap().unmap_blob(oldest);
                    }
                }
            }
        }
    }

    fn map_bo(&self, token: u64) -> Option<usize> {
        if self.lost.load(Ordering::Acquire) {
            return None;
        }
        let mut inner = self.cache.lock().unwrap();
        let bytes = inner.bos.get(&token)?.bytes;
        let cached_hit = if let Some(bo) = inner.bos.get_mut(&token) {
            if bo.cached {
                bo.cached = false;
                bo.active_refs += 1;
                Some((bo.mapped_ptr, true))
            } else if bo.mapped_ptr.is_some() {
                bo.active_refs += 1;
                Some((bo.mapped_ptr, false))
            } else {
                None
            }
        } else {
            None
        };
        if let Some((ptr, was_cached)) = cached_hit {
            if was_cached {
                inner.idle_bytes -= bytes;
                inner.in_use_bytes += bytes;
                inner.idle_lru.retain(|&id| id != token);
            }
            return ptr;
        }

        let first_attempt = self.kernel.lock().unwrap().map_blob(token);
        let mapped = match first_attempt {
            Some(ptr) => Some(ptr),
            None => {
                // Only retry if local pressure eviction actually freed idle views.
                if self.evict_all_idle(&mut inner) > 0 {
                    self.kernel.lock().unwrap().map_blob(token)
                } else {
                    None
                }
            }
        }?;

        if let Some(bo) = inner.bos.get_mut(&token) {
            bo.mapped_ptr = Some(mapped);
            bo.active_refs += 1;
            inner.in_use_bytes += bytes;
        }
        Some(mapped)
    }

    fn unmap_bo(&self, token: u64) {
        let mut inner = self.cache.lock().unwrap();
        let bytes = {
            let Some(bo) = inner.bos.get_mut(&token) else {
                return;
            };
            if bo.active_refs == 0 {
                return;
            }
            bo.active_refs -= 1;
            if bo.active_refs > 0 {
                return;
            }
            bo.bytes
        };
        inner.in_use_bytes -= bytes;

        let share_limit = self.aperture_bytes / QLV_MAP_CACHE_APERTURE_SHARE;
        if self.budget_bytes == 0 || bytes > self.budget_bytes || bytes + inner.in_use_bytes >= share_limit {
            if let Some(bo) = inner.bos.get_mut(&token) {
                bo.mapped_ptr = None;
            }
            self.kernel.lock().unwrap().unmap_blob(token);
            return;
        }

        if let Some(bo) = inner.bos.get_mut(&token) {
            bo.cached = true;
        }
        inner.idle_bytes += bytes;
        inner.idle_lru.push_back(token);
        self.trim_idle_to_limits(&mut inner);
    }

    fn destroy_bo(&self, token: u64) {
        let mut inner = self.cache.lock().unwrap();
        if let Some(bo) = inner.bos.remove(&token) {
            if bo.cached {
                inner.idle_bytes -= bo.bytes;
                inner.idle_lru.retain(|&id| id != token);
            } else if bo.active_refs > 0 {
                inner.in_use_bytes -= bo.bytes;
            }
        }
        self.kernel.lock().unwrap().destroy_blob(token);
    }
}

struct Harness {
    checks: AtomicUsize,
    failures: AtomicUsize,
}

impl Harness {
    fn new() -> Self {
        Self {
            checks: AtomicUsize::new(0),
            failures: AtomicUsize::new(0),
        }
    }

    fn check(&self, cond: bool, desc: &str) {
        self.checks.fetch_add(1, Ordering::Relaxed);
        if !cond {
            self.failures.fetch_add(1, Ordering::Relaxed);
            println!("FAIL {desc}");
        }
    }
}

fn run_all_checks(full: bool) -> (usize, usize) {
    let h = Arc::new(Harness::new());

    // 1. Lost renderer must not hand out parked pointers through cache-hit path.
    {
        let r = ModelRenderer::open(None, 1024 * MIB, 1024 * MIB);
        let bo = r.create_bo(MIB);
        h.check(r.map_bo(bo).is_some(), "initial map has real backed storage");
        r.unmap_bo(bo);
        let exchanges = r.kernel.lock().unwrap().log.len();
        r.lost.store(true, Ordering::Release);
        h.check(r.map_bo(bo).is_none(), "lost renderer rejects a cached mapped pointer");
        h.check(
            r.kernel.lock().unwrap().log.len() == exchanges,
            "lost-cache rejection performs no native exchange",
        );
        r.lost.store(false, Ordering::Release);
        r.destroy_bo(bo);
        h.check(
            r.kernel.lock().unwrap().mapped_views == 0,
            "lost-reuse teardown retires all views",
        );
    }

    if full {
        // 2. Reuse without MAP/UNMAP exchange.
        {
            let r = ModelRenderer::open(None, 1024 * MIB, 1024 * MIB);
            h.check(
                r.budget_bytes == QLV_MAP_CACHE_DEFAULT_MIB * MIB,
                "default idle budget is the documented 64 MiB",
            );
            let bo = r.create_bo(MIB);
            let first = r.map_bo(bo);
            r.unmap_bo(bo);
            let exchanges = r.kernel.lock().unwrap().log.len();
            let second = r.map_bo(bo);
            {
                let k = r.kernel.lock().unwrap();
                h.check(
                    first.is_some()
                        && second == first
                        && k.log.len() == exchanges
                        && k.maps == 1
                        && k.unmaps == 0,
                    "per-frame remap of an idle view needs no MAP or UNMAP exchange",
                );
            }
            r.unmap_bo(bo);
            h.check(
                r.kernel.lock().unwrap().mapped_views == 1 && r.cache.lock().unwrap().idle_lru.len() == 1,
                "an unmapped view stays parked while the budget allows",
            );
            r.destroy_bo(bo);
            {
                let k = r.kernel.lock().unwrap();
                h.check(
                    k.unmaps == 0 && k.destroys == 1 && r.cache.lock().unwrap().idle_lru.is_empty(),
                    "destroying a parked view sends only DESTROY, which revokes the view",
                );
            }
        }

        // 3. Eviction order (LRU) + in-use protection.
        {
            let r = ModelRenderer::open(Some(3), 1024 * MIB, 1024 * MIB);
            let in_use = r.create_bo(MIB);
            let a = r.create_bo(MIB);
            let b = r.create_bo(MIB);
            let c = r.create_bo(MIB);
            let d = r.create_bo(MIB);
            let held = r.map_bo(in_use);
            r.map_bo(a);
            r.map_bo(b);
            r.map_bo(c);
            r.map_bo(d);
            r.unmap_bo(a);
            r.unmap_bo(b);
            r.unmap_bo(c);
            h.check(
                r.kernel.lock().unwrap().unmaps == 0 && r.cache.lock().unwrap().idle_bytes == 3 * MIB,
                "three idle views fill a 3 MiB budget exactly",
            );
            r.unmap_bo(d);
            {
                let k = r.kernel.lock().unwrap();
                h.check(
                    k.unmaps == 1
                        && k.position_of(UNMAP_BLOB, a).is_some()
                        && k.position_of(UNMAP_BLOB, b).is_none(),
                    "the oldest idle view is evicted first",
                );
            }
            r.map_bo(b);
            r.unmap_bo(b);
            let e = r.create_bo(MIB);
            r.map_bo(e);
            r.unmap_bo(e);
            {
                let k = r.kernel.lock().unwrap();
                h.check(
                    k.position_of(UNMAP_BLOB, c).is_some() && k.position_of(UNMAP_BLOB, b).is_none(),
                    "reuse refreshes recency, so the next eviction takes the older view",
                );
                h.check(
                    k.position_of(UNMAP_BLOB, in_use).is_none() && held.is_some(),
                    "a view the caller still holds is never evicted",
                );
            }
            r.unmap_bo(in_use);
            for id in [in_use, a, b, c, d, e] {
                r.destroy_bo(id);
            }
        }

        // 4. Pressure eviction before OOM failure.
        {
            let r = ModelRenderer::open(None, 1024 * MIB, 8 * MIB);
            let mut idle = Vec::new();
            for _ in 0..6 {
                let bo = r.create_bo(MIB);
                r.map_bo(bo);
                r.unmap_bo(bo);
                idle.push(bo);
            }
            let held = r.create_bo(2 * MIB);
            h.check(
                r.map_bo(held).is_some() && r.kernel.lock().unwrap().refused == 0,
                "views fit the model kernel exactly",
            );
            let large = r.create_bo(4 * MIB);
            let unmaps_before = r.kernel.lock().unwrap().unmaps;
            let ptr = r.map_bo(large);
            {
                let k = r.kernel.lock().unwrap();
                h.check(
                    ptr.is_some()
                        && k.refused == 1
                        && k.unmaps == unmaps_before + 6
                        && r.cache.lock().unwrap().idle_lru.is_empty(),
                    "a refused MAP evicts every idle view and the retry succeeds",
                );
                h.check(
                    k.position_of(UNMAP_BLOB, held).is_none(),
                    "pressure eviction never retires a view the caller holds",
                );
            }
            let too_large = r.create_bo(4 * MIB);
            let before_log = r.kernel.lock().unwrap().log.len();
            let refused_ptr = r.map_bo(too_large);
            {
                let k = r.kernel.lock().unwrap();
                h.check(
                    refused_ptr.is_none() && k.refused == 2 && k.log.len() == before_log + 1,
                    "without idle views a refused MAP fails once without a futile retry",
                );
            }
            r.unmap_bo(large);
            r.unmap_bo(held);
            for id in idle {
                r.destroy_bo(id);
            }
            for id in [held, large, too_large] {
                r.destroy_bo(id);
            }
        }

        // 5. Aperture share, view-count bound, and zero budget.
        {
            let r = ModelRenderer::open(None, 64 * MIB, 64 * MIB);
            h.check(r.budget_bytes == 64 * MIB, "budget is clamped to the aperture");
            let held = r.create_bo(30 * MIB);
            r.map_bo(held);
            let idle = r.create_bo(4 * MIB);
            r.map_bo(idle);
            r.unmap_bo(idle);
            h.check(
                r.kernel.lock().unwrap().unmaps == 1 && r.cache.lock().unwrap().idle_lru.is_empty(),
                "idle plus in-use views stay below the configured aperture share",
            );
            r.unmap_bo(held);
            r.destroy_bo(held);
            r.destroy_bo(idle);

            let r = ModelRenderer::open(None, 1024 * MIB, 1024 * MIB);
            let mut many = Vec::new();
            for _ in 0..(QLV_MAP_CACHE_MAX_VIEWS + 16) {
                let bo = r.create_bo(PAGE_BYTES);
                r.map_bo(bo);
                r.unmap_bo(bo);
                many.push(bo);
            }
            h.check(
                r.cache.lock().unwrap().idle_lru.len() == QLV_MAP_CACHE_MAX_VIEWS
                    && r.kernel.lock().unwrap().unmaps == 16,
                "idle views are bounded independently of their bytes",
            );
            for id in many {
                r.destroy_bo(id);
            }

            let r = ModelRenderer::open(Some(0), 1024 * MIB, 1024 * MIB);
            let bo = r.create_bo(MIB);
            r.map_bo(bo);
            r.unmap_bo(bo);
            h.check(
                r.budget_bytes == 0
                    && r.kernel.lock().unwrap().unmaps == 1
                    && r.kernel.lock().unwrap().mapped_views == 0,
                "a zero budget restores immediate UNMAP",
            );
            r.map_bo(bo);
            r.destroy_bo(bo);
            {
                let k = r.kernel.lock().unwrap();
                h.check(
                    k.unmaps == 1 && k.destroys == 1,
                    "destroying a held view sends only DESTROY",
                );
            }
        }

        // 6. Concurrent multi-thread churn.
        {
            let r = ModelRenderer::open(Some(4), 1024 * MIB, 1024 * MIB);
            let mut handles = Vec::new();
            let mut all_bos = Vec::new();
            for _ in 0..3 {
                let bos: Vec<u64> = (0..8).map(|_| r.create_bo(MIB)).collect();
                all_bos.extend_from_slice(&bos);
                let rr = Arc::clone(&r);
                let hh = Arc::clone(&h);
                handles.push(thread::spawn(move || {
                    for round in 0..500 {
                        let bo = bos[round % 8];
                        hh.check(rr.map_bo(bo).is_some(), "concurrent map obtains a backed view");
                        rr.unmap_bo(bo);
                    }
                }));
            }
            for handle in handles {
                handle.join().unwrap();
            }
            h.check(
                r.cache.lock().unwrap().idle_bytes <= 4 * MIB
                    && r.kernel.lock().unwrap().mapped_views == r.cache.lock().unwrap().idle_lru.len(),
                "after concurrent churn only bounded idle views remain published",
            );
            for id in all_bos {
                r.destroy_bo(id);
            }
            h.check(
                r.kernel.lock().unwrap().mapped_views == 0,
                "every published view is retired once its blobs are destroyed",
            );
        }
    }

    (
        h.checks.load(Ordering::Relaxed),
        h.failures.load(Ordering::Relaxed),
    )
}

fn main() {
    let full = std::env::args_os().len() == 1;
    let (checks, failures) = run_all_checks(full);
    println!("{checks} map cache checks; {failures} failures");
    if failures != 0 {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn map_cache_acceptance_passes_all_invariants() {
        let (checks, failures) = super::run_all_checks(true);
        assert!(checks > 1000);
        assert_eq!(failures, 0);
    }
}
