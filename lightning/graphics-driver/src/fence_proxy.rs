//! Module: lightning.graphics_driver.fence_proxy
//! Purpose: Queue and pump CPU signals of WDDM monitored fences behind host timelines.
//! Created: 2026-12-25
//! Architecture: Pure `#![no_std]` Rust replacement for `fence_proxy.c` and `fence_proxy_abi.c`,
//! preserving the exact `fence_proxy.h` C ABI (`QlgFenceProxyInit`, `QlgFenceProxyQueue`,
//! `QlgFenceProxyPump`). Bounded arrays only; caller serializes calls without callback reentry.
use core::ffi::c_void;

pub const QLG_FENCE_PROXY_REQUESTS: usize = 256;
pub const QLG_FENCE_PROXY_OK: i32 = 0;
pub const QLG_FENCE_PROXY_FULL: i32 = 1;
pub const QLG_FENCE_PROXY_ORDER: i32 = 2;
pub const QLG_FENCE_PROXY_INVALID: i32 = 3;

const DUE: u8 = 1;
const BLOCKED: u8 = 2;
const SELECTED: u8 = 3;
const SENT: u8 = 4;

pub type CompletedFn =
    unsafe extern "C" fn(context: *mut c_void, timeline: u64, value: *mut u64) -> i32;
pub type SignalFn = unsafe extern "C" fn(
    context: *mut c_void,
    device: u32,
    count: u32,
    fences: *const u32,
    values: *const u64,
) -> i32;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct QlgFenceProxyOps {
    pub context: *mut c_void,
    pub completed: Option<CompletedFn>,
    pub signal: Option<SignalFn>,
}

impl Default for QlgFenceProxyOps {
    fn default() -> Self {
        Self {
            context: core::ptr::null_mut(),
            completed: None,
            signal: None,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct QlgFenceProxyRequest {
    pub timeline: u64,
    pub timeline_value: u64,
    pub device: u32,
    pub fence: u32,
    pub fence_value: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct QlgFenceProxyPolled {
    pub timeline: u64,
    pub value: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct QlgFenceProxyScratch {
    pub polled: [QlgFenceProxyPolled; QLG_FENCE_PROXY_REQUESTS],
    pub state: [u8; QLG_FENCE_PROXY_REQUESTS],
    pub fences: [u32; QLG_FENCE_PROXY_REQUESTS],
    pub values: [u64; QLG_FENCE_PROXY_REQUESTS],
}

impl Default for QlgFenceProxyScratch {
    fn default() -> Self {
        Self {
            polled: [QlgFenceProxyPolled::default(); QLG_FENCE_PROXY_REQUESTS],
            state: [0; QLG_FENCE_PROXY_REQUESTS],
            fences: [0; QLG_FENCE_PROXY_REQUESTS],
            values: [0; QLG_FENCE_PROXY_REQUESTS],
        }
    }
}

#[repr(C)]
pub struct QlgFenceProxy {
    pub ops: QlgFenceProxyOps,
    pub pending: [QlgFenceProxyRequest; QLG_FENCE_PROXY_REQUESTS],
    pub count: u32,
    pub polls: u64,
    pub signals: u64,
    pub scratch: QlgFenceProxyScratch,
}

impl Default for QlgFenceProxy {
    fn default() -> Self {
        Self {
            ops: QlgFenceProxyOps::default(),
            pending: [QlgFenceProxyRequest::default(); QLG_FENCE_PROXY_REQUESTS],
            count: 0,
            polls: 0,
            signals: 0,
            scratch: QlgFenceProxyScratch::default(),
        }
    }
}

/// Initialize new or drained storage, retaining a snapshot of `ops` even if `ops` aliases `proxy.ops`.
#[no_mangle]
pub unsafe extern "C" fn QlgFenceProxyInit(
    proxy: *mut QlgFenceProxy,
    ops: *const QlgFenceProxyOps,
) -> i32 {
    if proxy.is_null() || ops.is_null() {
        return QLG_FENCE_PROXY_INVALID;
    }
    let snapshot = *ops;
    if snapshot.completed.is_none() || snapshot.signal.is_none() {
        return QLG_FENCE_PROXY_INVALID;
    }
    core::ptr::write_bytes(proxy, 0, 1);
    (*proxy).ops = snapshot;
    QLG_FENCE_PROXY_OK
}

/// Enqueue one observable fence update behind a host timeline value.
#[no_mangle]
pub unsafe extern "C" fn QlgFenceProxyQueue(
    proxy: *mut QlgFenceProxy,
    request: *const QlgFenceProxyRequest,
) -> i32 {
    if proxy.is_null() || request.is_null() {
        return QLG_FENCE_PROXY_INVALID;
    }
    let proxy = &mut *proxy;
    let count = proxy.count as usize;
    if count > QLG_FENCE_PROXY_REQUESTS {
        return QLG_FENCE_PROXY_INVALID;
    }
    if count == QLG_FENCE_PROXY_REQUESTS {
        return QLG_FENCE_PROXY_FULL;
    }
    proxy.pending[count] = *request;
    proxy.count = (count + 1) as u32;
    QLG_FENCE_PROXY_OK
}

unsafe fn poll_timeline(
    proxy: &mut QlgFenceProxy,
    polled_count: &mut usize,
    timeline: u64,
    completed_fn: CompletedFn,
) -> Result<u64, i32> {
    for index in 0..*polled_count {
        if proxy.scratch.polled[index].timeline == timeline {
            return Ok(proxy.scratch.polled[index].value);
        }
    }
    let mut value = 0u64;
    let status = completed_fn(proxy.ops.context, timeline, &mut value);
    proxy.polls += 1;
    if status != QLG_FENCE_PROXY_OK {
        return Err(status);
    }
    proxy.scratch.polled[*polled_count] = QlgFenceProxyPolled { timeline, value };
    *polled_count += 1;
    Ok(value)
}

/// Publish due requests in per-fence order across timelines, batching distinct fences per device.
#[no_mangle]
pub unsafe extern "C" fn QlgFenceProxyPump(
    proxy: *mut QlgFenceProxy,
    signalled: *mut u32,
) -> i32 {
    if proxy.is_null() || signalled.is_null() {
        return QLG_FENCE_PROXY_INVALID;
    }
    let proxy = &mut *proxy;
    let total_pending = proxy.count as usize;
    let (Some(completed_fn), Some(signal_fn)) = (proxy.ops.completed, proxy.ops.signal) else {
        return QLG_FENCE_PROXY_INVALID;
    };
    if total_pending > QLG_FENCE_PROXY_REQUESTS {
        return QLG_FENCE_PROXY_INVALID;
    }
    proxy.scratch.state.fill(0);
    *signalled = 0;

    let mut polled_count = 0usize;
    for index in 0..total_pending {
        let request = proxy.pending[index];
        let blocked_earlier = (0..index).any(|other| {
            proxy.scratch.state[other] == BLOCKED
                && proxy.pending[other].device == request.device
                && proxy.pending[other].fence == request.fence
        });
        if blocked_earlier {
            proxy.scratch.state[index] = BLOCKED;
            continue;
        }
        let value = match poll_timeline(proxy, &mut polled_count, request.timeline, completed_fn) {
            Ok(v) => v,
            Err(status) => return status,
        };
        proxy.scratch.state[index] = if value >= request.timeline_value {
            DUE
        } else {
            BLOCKED
        };
    }

    let mut total = 0u32;
    let mut failure = QLG_FENCE_PROXY_OK;

    for index in 0..total_pending {
        if proxy.scratch.state[index] != DUE {
            continue;
        }
        let device = proxy.pending[index].device;
        let mut batch_count = 0usize;
        for other in index..total_pending {
            if proxy.scratch.state[other] != DUE || proxy.pending[other].device != device {
                continue;
            }
            let fence = proxy.pending[other].fence;
            if proxy.scratch.fences[..batch_count].contains(&fence) {
                continue;
            }
            proxy.scratch.fences[batch_count] = fence;
            proxy.scratch.values[batch_count] = proxy.pending[other].fence_value;
            proxy.scratch.state[other] = SELECTED;
            batch_count += 1;
        }
        let status = signal_fn(
            proxy.ops.context,
            device,
            batch_count as u32,
            proxy.scratch.fences.as_ptr(),
            proxy.scratch.values.as_ptr(),
        );
        for other in index..total_pending {
            if proxy.pending[other].device == device {
                if proxy.scratch.state[other] == SELECTED {
                    proxy.scratch.state[other] = if status == QLG_FENCE_PROXY_OK {
                        SENT
                    } else {
                        BLOCKED
                    };
                } else if status != QLG_FENCE_PROXY_OK && proxy.scratch.state[other] == DUE {
                    proxy.scratch.state[other] = BLOCKED;
                }
            }
        }
        if status == QLG_FENCE_PROXY_OK {
            proxy.signals += 1;
            total += batch_count as u32;
        } else if failure == QLG_FENCE_PROXY_OK {
            failure = status;
        }
    }

    let mut kept = 0usize;
    for index in 0..total_pending {
        if proxy.scratch.state[index] != SENT {
            proxy.pending[kept] = proxy.pending[index];
            kept += 1;
        }
    }
    proxy.count = kept as u32;
    *signalled = total;
    failure
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;

    const TIMELINES: usize = 4;
    const DEVICES: usize = 3;
    const FENCES: usize = 8;
    const FIRST_DEVICE: u32 = 1;
    const SECOND_DEVICE: u32 = 2;
    const FENCE_A: u32 = 1;
    const FENCE_B: u32 = 2;
    const HIGH_VALUE: u64 = 100;
    const LOW_VALUE: u64 = 3;
    const WAIT_VALUE: u64 = 90;
    const POLL_FAILURE: i32 = -41;
    const SIGNAL_FAILURE: i32 = -42;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct SignalRecord {
        device: u32,
        fence: u32,
        value: u64,
    }

    #[derive(Default)]
    struct Model {
        timeline: [u64; TIMELINES],
        values: [[u64; FENCES]; DEVICES],
        waits: [[u64; FENCES]; DEVICES],
        awakened: [[bool; FENCES]; DEVICES],
        log: Vec<SignalRecord>,
        signal_calls: u32,
        polls: [u32; TIMELINES],
        fail_call: u32,
        failed_device: u32,
        poll_failure: i32,
    }

    unsafe extern "C" fn completed(context: *mut c_void, timeline: u64, value: *mut u64) -> i32 {
        let state = &mut *context.cast::<Model>();
        assert!((timeline as usize) < TIMELINES);
        state.polls[timeline as usize] += 1;
        if state.poll_failure != 0 {
            return state.poll_failure;
        }
        *value = state.timeline[timeline as usize];
        0
    }

    unsafe extern "C" fn signal_fences(
        context: *mut c_void,
        device: u32,
        count: u32,
        fences: *const u32,
        values: *const u64,
    ) -> i32 {
        let state = &mut *context.cast::<Model>();
        assert!((device as usize) < DEVICES && count > 0 && (count as usize) <= FENCES);
        state.signal_calls += 1;
        if state.signal_calls == state.fail_call || device == state.failed_device {
            return SIGNAL_FAILURE;
        }
        let fences = core::slice::from_raw_parts(fences, count as usize);
        let values = core::slice::from_raw_parts(values, count as usize);
        for (i, (&fence, &val)) in fences.iter().zip(values).enumerate() {
            assert!((fence as usize) < FENCES);
            assert!(!fences[..i].contains(&fence));
            state.values[device as usize][fence as usize] = val;
            if val >= state.waits[device as usize][fence as usize] {
                state.awakened[device as usize][fence as usize] = true;
            }
            state.log.push(SignalRecord {
                device,
                fence,
                value: val,
            });
        }
        0
    }

    struct Harness {
        model: Box<Model>,
        proxy: Box<QlgFenceProxy>,
    }

    impl Harness {
        fn new() -> Self {
            let mut model = Box::new(Model::default());
            let mut proxy = Box::new(QlgFenceProxy::default());
            let ops = QlgFenceProxyOps {
                context: (&mut *model as *mut Model).cast(),
                completed: Some(completed),
                signal: Some(signal_fences),
            };
            assert_eq!(
                unsafe { QlgFenceProxyInit(&mut *proxy, &ops) },
                QLG_FENCE_PROXY_OK
            );
            Self { model, proxy }
        }

        fn queue(&mut self, timeline: u64, reached: u64, device: u32, fence: u32, value: u64) {
            let req = QlgFenceProxyRequest {
                timeline,
                timeline_value: reached,
                device,
                fence,
                fence_value: value,
            };
            assert_eq!(
                unsafe { QlgFenceProxyQueue(&mut *self.proxy, &req) },
                QLG_FENCE_PROXY_OK
            );
        }

        fn pump(&mut self) -> (i32, u32) {
            let mut signalled = 0u32;
            let rc = unsafe { QlgFenceProxyPump(&mut *self.proxy, &mut signalled) };
            (rc, signalled)
        }
    }

    #[test]
    fn null_pointers_are_rejected() {
        unsafe {
            assert_eq!(
                QlgFenceProxyInit(core::ptr::null_mut(), core::ptr::null()),
                QLG_FENCE_PROXY_INVALID
            );
            assert_eq!(
                QlgFenceProxyQueue(core::ptr::null_mut(), core::ptr::null()),
                QLG_FENCE_PROXY_INVALID
            );
            assert_eq!(
                QlgFenceProxyPump(core::ptr::null_mut(), core::ptr::null_mut()),
                QLG_FENCE_PROXY_INVALID
            );
        }
    }

    #[test]
    fn rewinds_publish_high_value_to_existing_waiters() {
        let mut h = Harness::new();
        h.model.timeline[0] = 1;
        h.model.timeline[1] = 1;
        h.model.waits[FIRST_DEVICE as usize][FENCE_A as usize] = WAIT_VALUE;
        h.queue(0, 1, FIRST_DEVICE, FENCE_A, HIGH_VALUE);
        h.queue(1, 1, FIRST_DEVICE, FENCE_A, LOW_VALUE);
        h.queue(1, 1, FIRST_DEVICE, FENCE_B, LOW_VALUE);
        assert_eq!(h.pump(), (0, 3));
        assert_eq!(h.proxy.count, 0);
        assert_eq!(h.model.signal_calls, 2);
        assert_eq!(h.model.log.len(), 3);
        assert_eq!(h.model.log[0].value, HIGH_VALUE);
        assert_eq!(h.model.log[2].fence, FENCE_A);
        assert_eq!(h.model.log[2].value, LOW_VALUE);
        assert!(h.model.awakened[FIRST_DEVICE as usize][FENCE_A as usize]);
        assert_eq!(h.model.values[FIRST_DEVICE as usize][FENCE_A as usize], LOW_VALUE);
        assert_eq!((h.model.polls[0], h.model.polls[1]), (1, 1));
    }

    #[test]
    fn repeated_and_increasing_values_remain_observable() {
        let mut h = Harness::new();
        h.queue(0, 0, FIRST_DEVICE, FENCE_A, LOW_VALUE);
        h.queue(0, 0, FIRST_DEVICE, FENCE_A, LOW_VALUE);
        h.queue(0, 0, FIRST_DEVICE, FENCE_A, HIGH_VALUE);
        assert_eq!(h.pump(), (0, 3));
        assert_eq!(h.model.signal_calls, 3);
        assert_eq!(
            h.model.log.iter().map(|r| r.value).collect::<Vec<_>>(),
            vec![LOW_VALUE, LOW_VALUE, HIGH_VALUE]
        );
        assert_eq!(h.model.polls[0], 1);
    }

    #[test]
    fn blocked_fence_preserves_order_without_blocking_other_fences() {
        let mut h = Harness::new();
        h.queue(0, 1, FIRST_DEVICE, FENCE_A, HIGH_VALUE);
        h.queue(1, 0, FIRST_DEVICE, FENCE_A, LOW_VALUE);
        h.queue(1, 0, FIRST_DEVICE, FENCE_B, LOW_VALUE);
        assert_eq!(h.pump(), (0, 1));
        assert_eq!(h.proxy.count, 2);
        assert_eq!(h.model.log[0].fence, FENCE_B);
        h.model.timeline[0] = 1;
        assert_eq!(h.pump(), (0, 2));
        assert_eq!(h.proxy.count, 0);
        assert_eq!((h.model.log[1].value, h.model.log[2].value), (HIGH_VALUE, LOW_VALUE));
    }

    #[test]
    fn signal_retry_preserves_only_unaccepted_updates() {
        let mut h = Harness::new();
        h.queue(0, 0, FIRST_DEVICE, FENCE_A, HIGH_VALUE);
        h.queue(0, 0, FIRST_DEVICE, FENCE_A, LOW_VALUE);
        h.queue(0, 0, FIRST_DEVICE, FENCE_A, 0);
        h.queue(1, 0, SECOND_DEVICE, FENCE_A, LOW_VALUE);
        h.model.fail_call = 2;
        assert_eq!(h.pump(), (SIGNAL_FAILURE, 2));
        assert_eq!(h.proxy.count, 2);
        assert_eq!(h.model.log[0].device, FIRST_DEVICE);
        assert_eq!(h.model.log[0].value, HIGH_VALUE);
        assert_eq!(h.model.log[1].device, SECOND_DEVICE);
        assert_eq!(
            (h.proxy.pending[0].fence_value, h.proxy.pending[1].fence_value),
            (LOW_VALUE, 0)
        );
        h.model.fail_call = 0;
        assert_eq!(h.pump(), (0, 2));
        assert_eq!(h.proxy.count, 0);
        assert_eq!((h.model.log[2].value, h.model.log[3].value), (LOW_VALUE, 0));
    }

    #[test]
    fn failed_device_does_not_block_other_devices() {
        let mut h = Harness::new();
        h.queue(0, 0, FIRST_DEVICE, FENCE_A, HIGH_VALUE);
        h.queue(0, 0, FIRST_DEVICE, FENCE_A, LOW_VALUE);
        h.queue(0, 0, SECOND_DEVICE, FENCE_A, LOW_VALUE);
        h.model.failed_device = FIRST_DEVICE;
        assert_eq!(h.pump(), (SIGNAL_FAILURE, 1));
        assert_eq!(h.proxy.count, 2);
        assert_eq!(h.model.log[0].device, SECOND_DEVICE);
        h.model.failed_device = 0;
        assert_eq!(h.pump(), (0, 2));
        assert_eq!(h.proxy.count, 0);
    }

    #[test]
    fn poll_failure_and_capacity_preserve_pending_state() {
        let mut h = Harness::new();
        for index in 0..QLG_FENCE_PROXY_REQUESTS {
            h.queue(
                (index % TIMELINES) as u64,
                0,
                FIRST_DEVICE,
                FENCE_A,
                index as u64,
            );
        }
        let req = QlgFenceProxyRequest::default();
        assert_eq!(
            unsafe { QlgFenceProxyQueue(&mut *h.proxy, &req) },
            QLG_FENCE_PROXY_FULL
        );
        h.model.poll_failure = POLL_FAILURE;
        assert_eq!(h.pump(), (POLL_FAILURE, 0));
        assert!(h.model.log.is_empty());
        assert_eq!(h.proxy.count as usize, QLG_FENCE_PROXY_REQUESTS);
        h.model.poll_failure = 0;
        assert_eq!(h.pump(), (0, QLG_FENCE_PROXY_REQUESTS as u32));
        assert_eq!(h.proxy.count, 0);
        assert_eq!(
            h.model.log.last().unwrap().value,
            (QLG_FENCE_PROXY_REQUESTS - 1) as u64
        );
        h.proxy.count = (QLG_FENCE_PROXY_REQUESTS + 1) as u32;
        assert_eq!(
            unsafe { QlgFenceProxyQueue(&mut *h.proxy, &req) },
            QLG_FENCE_PROXY_INVALID
        );
        assert_eq!(h.pump().0, QLG_FENCE_PROXY_INVALID);
    }

    #[test]
    fn initialization_snapshots_aliased_operations() {
        let mut h = Harness::new();
        let ops_ptr = &h.proxy.ops as *const QlgFenceProxyOps;
        assert_eq!(
            unsafe { QlgFenceProxyInit(&mut *h.proxy, ops_ptr) },
            QLG_FENCE_PROXY_OK
        );
        assert_eq!(h.proxy.ops.context, (&mut *h.model as *mut Model).cast());
        assert!(h.proxy.ops.completed.is_some());
        assert!(h.proxy.ops.signal.is_some());
    }
}
