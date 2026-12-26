// Module: qemu_lightning.opengl.reactos.wsi_policy
// Purpose: Pure-Rust NT5 WSI DIB geometry, mode-transition recheck, timer-keep, and async present queue policy.
// Created: 2026-12-25
// Architecture: Replaces 1,249 lines of C++ tests (reactos_wsi_dib_tests.cpp & reactos_wsi_present_queue_tests.cpp)
// with pure-Rust policy & tests matching reactos_wsi_dib.hpp and reactos_wsi_present_queue.hpp.

pub const DIB_PIXEL_BYTES: u32 = 4;
pub const MAXIMUM_DIB_BYTES: usize = 256 * 1024 * 1024;
pub const MINIMUM_SWAPCHAIN_IMAGES: u32 = 2;
pub const MAXIMUM_SWAPCHAIN_IMAGES: u32 = 16;
pub const SWAPCHAIN_DECIDED_EXTENT: u32 = 0xFFFF_FFFF;
pub const GPU_WINDOW_RECHECK_NS: u64 = 250_000_000;
pub const PRESENT_POLICY_REPORT_AT: u32 = 300;
pub const TIMER_KEEP_PERIOD_NS: u64 = 500_000_000;
pub const WANTED_TIMER_100NS: u32 = 10_000;
pub const RECEIPT_YIELD_POLLS: u32 = 32;
pub const RECEIPT_SLEEP_MS: u32 = 1;
pub const RECEIPT_STALL_LIMIT_NS: u64 = 2_000_000_000;

pub fn swapchain_allocation(base_bytes: usize, image_bytes: usize, images: u32) -> Option<usize> {
    if base_bytes == 0 || image_bytes == 0 || images == 0 || images > MAXIMUM_SWAPCHAIN_IMAGES {
        return None;
    }
    base_bytes.checked_add((images as usize).checked_mul(image_bytes)?)
}

pub fn dib_extent(width: u32, height: u32) -> Option<(usize, usize)> {
    if width == 0
        || height == 0
        || width > (i32::MAX as u32) / DIB_PIXEL_BYTES
        || height > (i32::MAX as u32)
    {
        return None;
    }
    let pitch = (width as usize) * (DIB_PIXEL_BYTES as usize);
    let bytes = pitch.checked_mul(height as usize)?;
    if bytes > MAXIMUM_DIB_BYTES {
        return None;
    }
    Some((pitch, bytes))
}

pub fn reported_extent(width: u32, height: u32) -> (u32, u32) {
    if width == 0 || height == 0 {
        (SWAPCHAIN_DECIDED_EXTENT, SWAPCHAIN_DECIDED_EXTENT)
    } else {
        (width, height)
    }
}

pub fn present_image_aperture_bytes(
    width: u32,
    height: u32,
    pitch_alignment: u32,
    page_bytes: u64,
) -> Option<u64> {
    if width == 0 || height == 0 || pitch_alignment == 0 || page_bytes == 0 {
        return None;
    }
    let packed = (width as u64).checked_mul(DIB_PIXEL_BYTES as u64)?;
    let align = pitch_alignment as u64;
    let pitch = packed.checked_add(align - 1)? / align * align;
    let size = pitch.checked_mul(height as u64)?;
    Some(size.checked_add(page_bytes - 1)? / page_bytes * page_bytes)
}

pub const fn use_present_worker(image_count: u32) -> bool {
    image_count >= MINIMUM_SWAPCHAIN_IMAGES && image_count <= MAXIMUM_SWAPCHAIN_IMAGES
}

#[derive(Clone, Copy, Default, Debug)]
pub struct GpuWindowRecheck {
    pub deferred: bool,
    pub due_ns: u64,
}

impl GpuWindowRecheck {
    pub fn defer(&mut self, export_wanted: bool, exported: bool) {
        self.deferred = export_wanted && !exported;
        self.due_ns = 0;
    }

    pub fn recheck<F: FnMut() -> bool>(&mut self, now_ns: u64, mut supported: F) -> bool {
        if !self.deferred || now_ns < self.due_ns {
            return false;
        }
        self.due_ns = now_ns.saturating_add(GPU_WINDOW_RECHECK_NS);
        if !supported() {
            return false;
        }
        self.deferred = false;
        true
    }

    pub fn recheck_receipts<A: FnMut() -> bool, S: FnMut() -> bool>(
        &mut self,
        now_ns: u64,
        mut allowed: A,
        supported: S,
    ) -> bool {
        if !self.deferred {
            if self.due_ns != 0 {
                return false;
            }
            if !allowed() {
                self.due_ns = u64::MAX;
                return false;
            }
            self.deferred = true;
        }
        self.recheck(now_ns, supported)
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct PresentPolicyReport {
    pub presents: u32,
    pub first_ns: u64,
}

impl PresentPolicyReport {
    pub fn due(&mut self, now_ns: u64) -> Option<u32> {
        if self.presents == u32::MAX {
            return None;
        }
        self.presents += 1;
        if self.presents == 1 {
            self.first_ns = now_ns;
            return Some(0);
        }
        if self.presents != PRESENT_POLICY_REPORT_AT {
            return None;
        }
        let elapsed = now_ns.saturating_sub(self.first_ns);
        let rate = if elapsed == 0 {
            0
        } else {
            ((PRESENT_POLICY_REPORT_AT as u64 - 1) * 1_000_000_000 / elapsed) as u32
        };
        Some(rate)
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct TimerKeep {
    pub due_ns: u64,
    pub restores: u32,
}

impl TimerKeep {
    pub fn keep<Q: FnMut() -> Option<u32>, S: FnMut()>(
        &mut self,
        now_ns: u64,
        mut query: Q,
        mut set: S,
    ) -> bool {
        if now_ns < self.due_ns {
            return false;
        }
        self.due_ns = now_ns.saturating_add(TIMER_KEEP_PERIOD_NS);
        let Some(current) = query() else {
            return false;
        };
        if current == 0 || current <= 2 * WANTED_TIMER_100NS {
            return false;
        }
        set();
        self.restores += 1;
        true
    }
}

#[derive(Default)]
pub struct PresentQueue {
    indices: [u32; MAXIMUM_SWAPCHAIN_IMAGES as usize],
    head: usize,
    count: usize,
    pub stopping: bool,
}

impl PresentQueue {
    pub fn push(&mut self, index: u32, image_count: u32) -> bool {
        if self.stopping
            || index >= image_count
            || image_count > MAXIMUM_SWAPCHAIN_IMAGES
            || self.count >= image_count as usize
        {
            return false;
        }
        for slot in 0..self.count {
            if self.indices[(self.head + slot) % MAXIMUM_SWAPCHAIN_IMAGES as usize] == index {
                return false;
            }
        }
        self.indices[(self.head + self.count) % MAXIMUM_SWAPCHAIN_IMAGES as usize] = index;
        self.count += 1;
        true
    }

    pub fn pop(&mut self) -> Option<u32> {
        if self.count == 0 {
            return None;
        }
        let idx = self.indices[self.head];
        self.head = (self.head + 1) % MAXIMUM_SWAPCHAIN_IMAGES as usize;
        self.count -= 1;
        Some(idx)
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiptState {
    Retired,
    Pending,
    Unavailable,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiptWait {
    Retired,
    Timeout,
    Unavailable,
    Failed,
}

pub const fn prefer_idle_image(
    candidate_pending: bool,
    candidate_order: u64,
    chosen_pending: bool,
    chosen_order: u64,
) -> bool {
    if candidate_pending != chosen_pending {
        !candidate_pending
    } else {
        candidate_pending && candidate_order < chosen_order
    }
}

pub fn wait_receipt<Q, Y, S, N>(
    timeout_ns: u64,
    mut query: Q,
    mut yield_fn: Y,
    mut sleep_ms: S,
    mut now_ns: N,
) -> ReceiptWait
where
    Q: FnMut() -> ReceiptState,
    Y: FnMut(),
    S: FnMut(u32),
    N: FnMut() -> u64,
{
    let mut start = 0u64;
    let mut poll = 0u32;
    loop {
        match query() {
            ReceiptState::Retired => return ReceiptWait::Retired,
            ReceiptState::Failed => return ReceiptWait::Failed,
            ReceiptState::Pending | ReceiptState::Unavailable => {}
        }
        let now = now_ns();
        if poll == 0 {
            start = now;
        }
        let elapsed = now.saturating_sub(start);
        if elapsed >= RECEIPT_STALL_LIMIT_NS {
            return ReceiptWait::Unavailable;
        }
        if timeout_ns != u64::MAX && elapsed >= timeout_ns {
            return ReceiptWait::Timeout;
        }
        if poll < RECEIPT_YIELD_POLLS {
            yield_fn();
        } else {
            sleep_ms(RECEIPT_SLEEP_MS);
        }
        poll = poll.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dib_geometry_recheck_timer_and_present_queue_policies() {
        assert_eq!(dib_extent(1920, 1080), Some((7680, 1920 * 1080 * 4)));
        assert_eq!(dib_extent(0, 10), None);
        assert_eq!(dib_extent(16384, 16384), None); // > 256 MiB
        assert_eq!(reported_extent(0, 64), (SWAPCHAIN_DECIDED_EXTENT, SWAPCHAIN_DECIDED_EXTENT));
        assert_eq!(reported_extent(320, 240), (320, 240));
        assert_eq!(swapchain_allocation(64, 128, 3), Some(448));
        assert_eq!(swapchain_allocation(64, 128, 17), None);
        assert_eq!(present_image_aperture_bytes(100, 100, 256, 4096), Some(53_248));

        let mut recheck = GpuWindowRecheck::default();
        recheck.defer(true, false);
        assert!(!recheck.recheck(100, || false));
        assert!(!recheck.recheck(200, || true)); // rate-limited until due_ns
        assert!(recheck.recheck(100 + GPU_WINDOW_RECHECK_NS, || true));
        assert!(!recheck.recheck(1_000_000_000, || true)); // fires once

        let mut keep = TimerKeep::default();
        let mut restored = false;
        assert!(keep.keep(1_000, || Some(156_250), || restored = true));
        assert!(restored && keep.restores == 1);
        let mut healthy = TimerKeep::default();
        assert!(!healthy.keep(1_000, || Some(10_000), || panic!("should not set")));

        let mut q = PresentQueue::default();
        assert!(q.push(0, 3));
        assert!(q.push(1, 3));
        assert!(!q.push(1, 3)); // duplicate rejected
        assert_eq!(q.pop(), Some(0));
        assert_eq!(q.pop(), Some(1));
        assert_eq!(q.pop(), None);

        // Receipt wait steady-state costs 0 clock reads
        let mut clock_reads = 0u32;
        assert_eq!(
            wait_receipt(
                1000,
                || ReceiptState::Retired,
                || {},
                |_| {},
                || {
                    clock_reads += 1;
                    0
                }
            ),
            ReceiptWait::Retired
        );
        assert_eq!(clock_reads, 0);
        assert!(prefer_idle_image(false, 10, true, 1));
        assert!(prefer_idle_image(true, 1, true, 2));
    }
}
