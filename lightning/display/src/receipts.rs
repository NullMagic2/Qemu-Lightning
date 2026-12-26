//! Module: lightning.display.receipts
//! Purpose: Bounded actual-consumer presentation receipt tracker (`ui/lightning-presentation.h`).
//! Created: 2026-12-25

use crate::types::{
    LIGHTNING_PRESENTATION_CONSUMERS, LIGHTNING_PRESENTATION_HISTORY, LightningPresentationStatus,
};

#[derive(Clone, Copy, Default)]
struct Frame {
    serial: u64,
    expected: u32,
    acknowledged: u32,
    committed: bool,
    failed: bool,
    cancelled: bool,
}

pub struct LightningPresentationReceipts {
    consumers: [u32; LIGHTNING_PRESENTATION_CONSUMERS],
    frames: [Frame; LIGHTNING_PRESENTATION_HISTORY],
    next_consumer: u32,
    offered: u64,
    accepted: u64,
    consumed: u64,
    rejected: u64,
    cancelled: u64,
    superseded: u64,
}

impl Default for LightningPresentationReceipts {
    fn default() -> Self {
        Self::new()
    }
}

impl LightningPresentationReceipts {
    pub fn new() -> Self {
        Self {
            consumers: [0; LIGHTNING_PRESENTATION_CONSUMERS],
            frames: [Frame::default(); LIGHTNING_PRESENTATION_HISTORY],
            next_consumer: 1,
            offered: 0,
            accepted: 0,
            consumed: 0,
            rejected: 0,
            cancelled: 0,
            superseded: 0,
        }
    }

    fn consumer_index(&self, consumer: u32) -> Option<usize> {
        if consumer == 0 {
            return None;
        }
        self.consumers.iter().position(|&c| c == consumer)
    }

    fn find_index(&self, serial: u64) -> Option<usize> {
        if serial == 0 {
            return None;
        }
        self.frames.iter().position(|f| f.serial == serial)
    }

    fn finish(&mut self, index: usize) {
        let frame = self.frames[index];
        if !frame.committed {
            return;
        }
        if frame.failed {
            self.rejected = self.rejected.max(frame.serial);
            self.frames[index] = Frame::default();
        } else if frame.cancelled {
            self.frames[index] = Frame::default();
        } else if frame.expected != 0 && frame.acknowledged == frame.expected {
            self.consumed = self.consumed.max(frame.serial);
            self.frames[index] = Frame::default();
        }
    }

    pub fn join(&mut self) -> u32 {
        if self.next_consumer == 0 {
            return 0;
        }
        for slot in &mut self.consumers {
            if *slot == 0 {
                let id = self.next_consumer;
                *slot = id;
                self.next_consumer = if id == u32::MAX { 0 } else { id + 1 };
                return id;
            }
        }
        0
    }

    pub fn leave(&mut self, consumer: u32) {
        let Some(index) = self.consumer_index(consumer) else {
            return;
        };
        let bit = 1u32 << index;
        for i in 0..self.frames.len() {
            if (self.frames[i].expected & bit) != 0 {
                self.cancelled = self.cancelled.max(self.frames[i].serial);
                self.frames[i].cancelled = true;
                self.finish(i);
            }
        }
        self.consumers[index] = 0;
    }

    fn prepare_frame(&mut self, serial: u64, consumers: &[u32], replay: bool) -> bool {
        if serial == 0 || consumers.is_empty() || consumers.len() > LIGHTNING_PRESENTATION_CONSUMERS
        {
            return false;
        }
        let valid_serial = if replay {
            serial == self.offered && serial == self.accepted && serial > self.rejected
        } else {
            serial > self.offered
        };
        if !valid_serial {
            return false;
        }

        let mut expected = 0u32;
        for &consumer in consumers {
            let Some(slot) = self.consumer_index(consumer) else {
                return false;
            };
            let bit = 1u32 << slot;
            if (expected & bit) != 0 {
                return false;
            }
            expected |= bit;
        }

        let candidate = if replay {
            self.find_index(serial)
        } else {
            None
        }
        .or_else(|| self.frames.iter().position(|f| f.serial == 0))
        .unwrap_or_else(|| {
            let oldest = self
                .frames
                .iter()
                .enumerate()
                .min_by_key(|(_, f)| f.serial)
                .map(|(i, _)| i)
                .unwrap_or(0);
            self.superseded = self.superseded.saturating_add(1);
            oldest
        });

        self.frames[candidate] = Frame {
            serial,
            expected,
            acknowledged: 0,
            committed: replay,
            failed: false,
            cancelled: false,
        };
        self.offered = serial;
        true
    }

    pub fn begin(&mut self, serial: u64, consumers: &[u32]) -> bool {
        self.prepare_frame(serial, consumers, false)
    }

    pub fn replay(&mut self, serial: u64, consumers: &[u32]) -> bool {
        self.prepare_frame(serial, consumers, true)
    }

    pub fn commit(&mut self, serial: u64, accepted: bool) -> bool {
        let Some(idx) = self.find_index(serial) else {
            return false;
        };
        if self.frames[idx].committed {
            return false;
        }
        self.frames[idx].committed = true;
        if accepted {
            self.accepted = self.accepted.max(serial);
        }
        self.frames[idx].failed |= !accepted;
        self.finish(idx);
        true
    }

    pub fn consumed(&mut self, serial: u64, consumer: u32, success: bool) -> bool {
        let Some(idx) = self.find_index(serial) else {
            return false;
        };
        let Some(slot) = self.consumer_index(consumer) else {
            return false;
        };
        if self.frames[idx].cancelled {
            return false;
        }
        let bit = 1u32 << slot;
        if (self.frames[idx].expected & bit) == 0 || (self.frames[idx].acknowledged & bit) != 0 {
            return false;
        }
        self.frames[idx].acknowledged |= bit;
        self.frames[idx].failed |= !success;
        self.finish(idx);
        true
    }

    pub fn cancel(&mut self) {
        for frame in &self.frames {
            self.cancelled = self.cancelled.max(frame.serial);
        }
        self.frames = [Frame::default(); LIGHTNING_PRESENTATION_HISTORY];
        self.accepted = 0;
    }

    pub fn status(&self) -> LightningPresentationStatus {
        LightningPresentationStatus {
            offered_serial: self.offered,
            accepted_serial: self.accepted,
            consumed_serial: self.consumed,
            rejected_serial: self.rejected,
            cancelled_serial: self.cancelled,
            superseded_frames: self.superseded,
            active_consumers: self.consumers.iter().filter(|&&c| c != 0).count() as u32,
            pending_frames: self.frames.iter().filter(|f| f.serial != 0).count() as u32,
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn lightning_presentation_new() -> *mut LightningPresentationReceipts {
    Box::into_raw(Box::new(LightningPresentationReceipts::new()))
}

/// # Safety
/// `owner` must be null or a pointer returned by `lightning_presentation_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_presentation_free(owner: *mut LightningPresentationReceipts) {
    if !owner.is_null() {
        unsafe { drop(Box::from_raw(owner)) };
    }
}

/// # Safety
/// `owner` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_presentation_join(
    owner: *mut LightningPresentationReceipts,
) -> u32 {
    let Some(owner) = (unsafe { owner.as_mut() }) else {
        return 0;
    };
    owner.join()
}

/// # Safety
/// `owner` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_presentation_leave(
    owner: *mut LightningPresentationReceipts,
    consumer: u32,
) {
    if let Some(owner) = unsafe { owner.as_mut() } {
        owner.leave(consumer);
    }
}

/// # Safety
/// `owner` must be null or valid; `consumers` must be readable for `count` items if non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_presentation_begin(
    owner: *mut LightningPresentationReceipts,
    serial: u64,
    consumers: *const u32,
    count: usize,
) -> bool {
    let Some(owner) = (unsafe { owner.as_mut() }) else {
        return false;
    };
    if consumers.is_null() || count == 0 || count > LIGHTNING_PRESENTATION_CONSUMERS {
        return false;
    }
    let slice = unsafe { core::slice::from_raw_parts(consumers, count) };
    owner.begin(serial, slice)
}

/// # Safety
/// `owner` must be null or valid; `consumers` must be readable for `count` items if non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_presentation_replay(
    owner: *mut LightningPresentationReceipts,
    serial: u64,
    consumers: *const u32,
    count: usize,
) -> bool {
    let Some(owner) = (unsafe { owner.as_mut() }) else {
        return false;
    };
    if consumers.is_null() || count == 0 || count > LIGHTNING_PRESENTATION_CONSUMERS {
        return false;
    }
    let slice = unsafe { core::slice::from_raw_parts(consumers, count) };
    owner.replay(serial, slice)
}

/// # Safety
/// `owner` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_presentation_commit(
    owner: *mut LightningPresentationReceipts,
    serial: u64,
    accepted: bool,
) -> bool {
    let Some(owner) = (unsafe { owner.as_mut() }) else {
        return false;
    };
    owner.commit(serial, accepted)
}

/// # Safety
/// `owner` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_presentation_consumed(
    owner: *mut LightningPresentationReceipts,
    serial: u64,
    consumer: u32,
    success: bool,
) -> bool {
    let Some(owner) = (unsafe { owner.as_mut() }) else {
        return false;
    };
    owner.consumed(serial, consumer, success)
}

/// # Safety
/// `owner` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_presentation_cancel(owner: *mut LightningPresentationReceipts) {
    if let Some(owner) = unsafe { owner.as_mut() } {
        owner.cancel();
    }
}

/// # Safety
/// `owner` and `status` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_presentation_status(
    owner: *const LightningPresentationReceipts,
    status: *mut LightningPresentationStatus,
) -> bool {
    let (Some(owner), Some(status)) = (unsafe { owner.as_ref() }, unsafe { status.as_mut() })
    else {
        return false;
    };
    *status = owner.status();
    true
}
