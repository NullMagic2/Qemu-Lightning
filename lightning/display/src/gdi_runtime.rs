//! Module: lightning.display.gdi_runtime
//! Purpose: Main-loop GDI runtime coordinating GPU execution, publication pool, IRQs, and receipts.
//! Created: 2026-12-25

use crate::cadence::{MAXIMUM_CLOCK_NS, advance_deadline, refresh_period};
use crate::gdi_controller::{GdiGpuOps, LightningGdiController};
use crate::types::{
    LIGHTNING_GDI_CAP_COMPLETION_IRQ, LIGHTNING_GDI_CAP_CONSUMER_RECEIPTS,
    LIGHTNING_GDI_CONSUMER_CANCELLED, LIGHTNING_GDI_CONSUMER_REPLAYED,
    LIGHTNING_GDI_CONSUMER_SUCCESS, LIGHTNING_GDI_FLAG_RESETTING, LIGHTNING_GDI_FLUSH,
    LIGHTNING_GDI_GPU_FAILURE, LIGHTNING_GDI_IRQ_COMPLETED, LIGHTNING_GDI_IRQ_LOST,
    LIGHTNING_GDI_IRQ_MASK, LIGHTNING_GDI_IRQ_RETIRED, LIGHTNING_GDI_LOST,
    LIGHTNING_GDI_MAX_PENDING_FENCES, LIGHTNING_GDI_PRESENTATION_CONSUMER_CLOCK,
    LIGHTNING_GDI_PRESENTATION_FAILED, LIGHTNING_GDI_PRESENTATION_PENDING,
    LIGHTNING_GDI_PRESENTATION_SUPPORTED, LIGHTNING_GDI_PUBLICATION_CONSUMERS,
    LIGHTNING_GDI_REG_ACCEPTED_SEQUENCE, LIGHTNING_GDI_REG_CAPABILITIES,
    LIGHTNING_GDI_REG_COMMAND, LIGHTNING_GDI_REG_COMPLETED_SEQUENCE,
    LIGHTNING_GDI_REG_CONSUMED_EPOCH, LIGHTNING_GDI_REG_CONSUMED_MODE_GENERATION,
    LIGHTNING_GDI_REG_CONSUMED_SEQUENCE, LIGHTNING_GDI_REG_EPOCH, LIGHTNING_GDI_REG_FLAGS,
    LIGHTNING_GDI_REG_IRQ, LIGHTNING_GDI_REG_IRQ_ENABLE, LIGHTNING_GDI_REG_MODE_GENERATION,
    LIGHTNING_GDI_REG_PRESENTATION_FLAGS, LIGHTNING_GDI_REG_RESET_GENERATION,
    LIGHTNING_GDI_REG_RESULT, LIGHTNING_GDI_REG_STATUS, LIGHTNING_GDI_RESET,
    LightningGdiExternalLookup, LightningGdiFrame, LightningGdiGpuDiagnostics,
    LightningGdiGpuImage, LightningGdiGpuResult, LightningGdiPresentDiagnostics,
    LightningGdiUiOps,
};
use core::ffi::{CStr, c_void};

const ACTIVE_POLL_NS: u64 = 100_000;
const PROBE_RETRY_NS: u64 = 100_000_000;

/// Trait implemented by the real GL publication pool (`LightningGdiPublication`) and test mocks.
pub trait GdiPublicationOps<G: GdiGpuOps>: Sized {
    fn prepare(&mut self) -> LightningGdiGpuResult;
    fn begin(&mut self, gpu: &mut G, frame: &LightningGdiFrame) -> LightningGdiGpuResult;
    fn poll(&mut self) -> LightningGdiGpuResult;
    fn fill_diagnostics(&self, diagnostics: &mut LightningGdiGpuDiagnostics);
    fn error(&self) -> (u32, u32);
    fn share_fence(&self) -> *mut c_void;
    fn ready(&self) -> Option<(LightningGdiGpuImage, LightningGdiFrame)>;
    fn commit(&mut self, fences: &[*mut c_void], success: bool) -> bool;
    fn detach(&mut self, fences: &[*mut c_void], success: bool) -> bool;
    fn cancel(&mut self);
    fn has_current(&self) -> bool;
    fn needs_poll(&self) -> bool;
    fn delete_detached(self) -> Result<(), Self>;
}

#[derive(Clone, Copy, Default)]
struct ConsumerFrame {
    serial: u64,
    mode_generation: u32,
    epoch: u32,
    revision: u32,
    accepted: bool,
    observed: bool,
    success: bool,
    cancelled: bool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum WriteEffect {
    None,
    Schedule,
    Interrupt,
    Submit,
}

fn after(now: u64, interval: u64) -> u64 {
    let clamped = now.min(MAXIMUM_CLOCK_NS);
    clamped + interval.min(MAXIMUM_CLOCK_NS - clamped)
}

pub struct GdiRuntime<G: GdiGpuOps, P: GdiPublicationOps<G>> {
    ops: LightningGdiUiOps,
    opaque: *mut c_void,
    controller: LightningGdiController,
    gpu: G,
    publication: Option<P>,
    preflight_ticket: u64,
    deadline: u64,
    published_frames: u64,
    irq_pending: u32,
    irq_enabled: u32,
    observed_completion: u32,
    observed_reset: u32,
    consumer_frames: [ConsumerFrame; LIGHTNING_GDI_MAX_PENDING_FENCES],
    next_presentation: u64,
    latest_presentation: u64,
    consumed_presentation: u64,
    consumed_generation: u32,
    consumed_epoch: u32,
    consumed_revision: u32,
    consumer_failure: bool,
    probed: bool,
    failed: bool,
    paused: bool,
    detach_requested: bool,
    mailbox: bool,
    pump_ui_available: bool,
    pump_clock_paced: bool,
    last_write: WriteEffect,
    held_sequence: u32,
    released_sequence: u32,
    expired_sequence: u32,
    hold_until: u64,
    hold_expired: u64,
    flush_requests: u64,
    deferred_wakes: u64,
}

impl<G: GdiGpuOps, P: GdiPublicationOps<G>> GdiRuntime<G, P> {
    pub fn new(ops: LightningGdiUiOps, opaque: *mut c_void, gpu: G, publication: P) -> Option<Self> {
        if ops.supported.is_none()
            || ops.make_current.is_none()
            || ops.publish.is_none()
            || ops.detach.is_none()
            || ops.sharing.is_none()
        {
            return None;
        }
        Some(Self {
            ops,
            opaque,
            controller: LightningGdiController::new(),
            gpu,
            publication: Some(publication),
            preflight_ticket: 0,
            deadline: 0,
            published_frames: 0,
            irq_pending: 0,
            irq_enabled: 0,
            observed_completion: 0,
            observed_reset: 0,
            consumer_frames: [ConsumerFrame::default(); LIGHTNING_GDI_MAX_PENDING_FENCES],
            next_presentation: 1,
            latest_presentation: 0,
            consumed_presentation: 0,
            consumed_generation: 0,
            consumed_epoch: 0,
            consumed_revision: 0,
            consumer_failure: false,
            probed: false,
            failed: false,
            paused: true,
            detach_requested: false,
            mailbox: false,
            pump_ui_available: false,
            pump_clock_paced: false,
            last_write: WriteEffect::None,
            held_sequence: 0,
            released_sequence: 0,
            expired_sequence: 0,
            hold_until: 0,
            hold_expired: 0,
            flush_requests: 0,
            deferred_wakes: 0,
        })
    }

    fn presentation_supported(&self) -> bool {
        self.ops
            .presentation_supported
            .is_some_and(|f| unsafe { f(self.opaque) })
    }

    fn consumer_paced(&self) -> bool {
        self.presentation_supported()
            && self
                .ops
                .consumer_paced
                .is_some_and(|f| unsafe { f(self.opaque) })
    }

    fn presentation_pending(&self) -> bool {
        self.latest_presentation != 0 && self.latest_presentation > self.consumed_presentation
    }

    fn cancel_presentations(&mut self) {
        self.consumer_frames = [ConsumerFrame::default(); LIGHTNING_GDI_MAX_PENDING_FENCES];
        self.latest_presentation = 0;
        self.consumed_presentation = 0;
        self.consumed_generation = 0;
        self.consumed_epoch = 0;
        self.consumed_revision = 0;
    }

    fn display_demand(&self, now: u64, clock_paced: bool) -> bool {
        if clock_paced {
            !self.presentation_pending()
        } else {
            now >= self.deadline
        }
    }

    fn track_hold(&mut self, now: u64, refresh_millihz: u32) {
        let held = self.controller.held();
        if held != self.held_sequence {
            self.held_sequence = held;
            self.hold_until = if held == 0 {
                0
            } else {
                after(now, refresh_period(refresh_millihz) as u64)
            };
        }
    }

    fn hold_permitted(&self, now: u64, ui_available: bool, clock_paced: bool) -> bool {
        let held = self.controller.held();
        self.mailbox
            && self.probed
            && !self.failed
            && !self.paused
            && !self.detach_requested
            && ui_available
            && held != 0
            && held == self.held_sequence
            && held != self.released_sequence
            && now < self.hold_until
            && !self.display_demand(now, clock_paced)
    }

    fn hold_wake(&self, clock_paced: bool) -> u64 {
        if clock_paced {
            self.hold_until
        } else {
            self.hold_until.min(self.deadline)
        }
    }

    fn observe_consumer(&mut self, frame: ConsumerFrame) {
        if !frame.accepted || !frame.observed {
            return;
        }
        if !frame.success {
            self.consumer_failure = true;
            return;
        }
        let epoch = self.controller.read(LIGHTNING_GDI_REG_EPOCH).unwrap_or(0);
        let generation = self
            .controller
            .read(LIGHTNING_GDI_REG_MODE_GENERATION)
            .unwrap_or(0);
        if frame.epoch != epoch
            || frame.mode_generation != generation
            || frame.serial <= self.consumed_presentation
        {
            return;
        }
        self.consumed_presentation = frame.serial;
        self.consumed_generation = frame.mode_generation;
        self.consumed_epoch = frame.epoch;
        self.consumed_revision = frame.revision;
    }

    fn begin_consumer(&mut self, frame: &LightningGdiFrame) -> Option<usize> {
        if !self.presentation_supported() {
            return None;
        }
        if self.next_presentation == 0 {
            self.consumer_failure = true;
            return None;
        }
        let serial = self.next_presentation;
        self.next_presentation = if serial == u64::MAX { 0 } else { serial + 1 };
        let idx = ((serial - 1) as usize) % self.consumer_frames.len();
        self.consumer_frames[idx] = ConsumerFrame {
            serial,
            mode_generation: frame.mode_generation,
            epoch: frame.epoch,
            revision: frame.revision,
            accepted: false,
            observed: false,
            success: false,
            cancelled: false,
        };
        self.latest_presentation = serial;
        Some(idx)
    }

    fn update_interrupt(&self, retrigger: bool) {
        if let Some(cb) = self.ops.interrupt {
            unsafe { cb(self.opaque, (self.irq_pending & self.irq_enabled) != 0, retrigger) };
        }
    }

    fn observe_completion(&mut self) {
        let completion = self
            .controller
            .read(LIGHTNING_GDI_REG_COMPLETED_SEQUENCE)
            .unwrap_or(0);
        let reset = self
            .controller
            .read(LIGHTNING_GDI_REG_RESET_GENERATION)
            .unwrap_or(0);
        if completion > self.observed_completion {
            self.irq_pending |= LIGHTNING_GDI_IRQ_COMPLETED;
        }
        if reset != self.observed_reset {
            self.irq_pending |= LIGHTNING_GDI_IRQ_RETIRED;
        }
        self.observed_completion = completion;
        self.observed_reset = reset;
        self.update_interrupt(false);
    }

    fn fail(&mut self, stage: &'static CStr, result: u32) {
        if self.failed {
            return;
        }
        self.failed = true;
        self.paused = true;
        self.irq_pending |= LIGHTNING_GDI_IRQ_LOST;
        self.update_interrupt(false);
        self.cancel_presentations();
        self.controller.set_available(false);
        if let Some(pub_pool) = self.publication.as_mut() {
            pub_pool.cancel();
        }
        if let Some(cb) = self.ops.failure {
            let (pool_stage, pool_gl_error) = self
                .publication
                .as_ref()
                .map_or((0, 0), GdiPublicationOps::error);
            unsafe { cb(self.opaque, stage.as_ptr(), result, pool_stage, pool_gl_error) };
        }
    }

    fn detach(&mut self) -> bool {
        if let Some(cb) = self.ops.cancel_presentation {
            unsafe { cb(self.opaque) };
        }
        if let Some(pub_pool) = self.publication.as_mut() {
            pub_pool.cancel();
        }
        let has_current = self
            .publication
            .as_ref()
            .is_some_and(GdiPublicationOps::has_current);
        if has_current {
            let mut fences = [core::ptr::null_mut(); LIGHTNING_GDI_PUBLICATION_CONSUMERS];
            let mut count = 0usize;
            let published = unsafe {
                (self.ops.detach.unwrap())(
                    self.opaque,
                    fences.as_mut_ptr(),
                    fences.len(),
                    &mut count,
                )
            };
            if !unsafe { (self.ops.make_current.unwrap())(self.opaque) } {
                self.fail(c"detach_make_current", 0);
                return false;
            }
            let valid_count = count <= fences.len();
            let detached = valid_count
                && self
                    .publication
                    .as_mut()
                    .is_some_and(|p| p.detach(&fences[..count], published));
            if !detached {
                self.fail(c"detach_consumer_retirement", 0);
                return false;
            }
        }
        self.detach_requested = false;
        true
    }

    pub fn set_external_lookup(&mut self, lookup: LightningGdiExternalLookup, opaque: *mut c_void) {
        self.gpu.set_external_lookup(lookup, opaque);
        self.controller.set_external_available(lookup.is_some());
    }

    pub fn set_mailbox(&mut self, enabled: bool) {
        self.mailbox = enabled;
        self.controller.set_mailbox(enabled);
    }

    pub fn read(&self, address: u32) -> Option<u32> {
        match address {
            LIGHTNING_GDI_REG_IRQ => Some(self.irq_pending),
            LIGHTNING_GDI_REG_IRQ_ENABLE => Some(self.irq_enabled),
            LIGHTNING_GDI_REG_CONSUMED_SEQUENCE => Some(self.consumed_revision),
            LIGHTNING_GDI_REG_CONSUMED_EPOCH => Some(self.consumed_epoch),
            LIGHTNING_GDI_REG_CONSUMED_MODE_GENERATION => Some(self.consumed_generation),
            LIGHTNING_GDI_REG_PRESENTATION_FLAGS => Some(
                (if self.presentation_supported() {
                    LIGHTNING_GDI_PRESENTATION_SUPPORTED
                } else {
                    0
                }) | (if self.presentation_pending() {
                    LIGHTNING_GDI_PRESENTATION_PENDING
                } else {
                    0
                }) | (if self.consumer_failure {
                    LIGHTNING_GDI_PRESENTATION_FAILED
                } else {
                    0
                }) | (if self.consumer_paced() {
                    LIGHTNING_GDI_PRESENTATION_CONSUMER_CLOCK
                } else {
                    0
                }),
            ),
            _ => {
                let mut val = self.controller.read(address)?;
                if address == LIGHTNING_GDI_REG_CAPABILITIES && val != 0 {
                    if self.ops.interrupt.is_some() {
                        val |= LIGHTNING_GDI_CAP_COMPLETION_IRQ;
                    }
                    if self.presentation_supported() {
                        val |= LIGHTNING_GDI_CAP_CONSUMER_RECEIPTS;
                    }
                }
                Some(val)
            }
        }
    }

    pub fn cancel(&mut self) {
        self.paused = true;
        self.detach_requested = true;
        self.held_sequence = 0;
        self.released_sequence = 0;
        self.expired_sequence = 0;
        self.hold_until = 0;
        self.cancel_presentations();
        if let Some(pub_pool) = self.publication.as_mut() {
            pub_pool.cancel();
        }
        if !self.controller.reset_complete() {
            self.controller.request_reset();
        }
    }

    pub fn interrupt_reset(&mut self) {
        self.irq_pending = 0;
        self.irq_enabled = 0;
        self.update_interrupt(false);
    }

    pub fn consumed(&mut self, serial: u64, result: u32) {
        if self.failed
            || self.paused
            || serial == 0
            || !(LIGHTNING_GDI_CONSUMER_SUCCESS..=LIGHTNING_GDI_CONSUMER_REPLAYED).contains(&result)
        {
            return;
        }
        let idx = ((serial - 1) as usize) % self.consumer_frames.len();
        if self.consumer_frames[idx].serial != serial || self.consumer_frames[idx].observed {
            return;
        }
        if result == LIGHTNING_GDI_CONSUMER_REPLAYED {
            if self.consumer_frames[idx].accepted
                && self.next_presentation != 0
                && serial == self.next_presentation - 1
            {
                self.consumer_frames[idx].cancelled = false;
                self.latest_presentation = serial;
            }
            return;
        }
        if result == LIGHTNING_GDI_CONSUMER_CANCELLED {
            self.consumer_frames[idx].cancelled = true;
            if self.latest_presentation == serial {
                self.latest_presentation = 0;
            }
            return;
        }
        if self.consumer_frames[idx].cancelled {
            return;
        }
        self.consumer_frames[idx].observed = true;
        self.consumer_frames[idx].success = result == LIGHTNING_GDI_CONSUMER_SUCCESS;
        let frame = self.consumer_frames[idx];
        self.observe_consumer(frame);
    }

    pub fn write(
        &mut self,
        address: u32,
        value: u32,
        bar4: Option<&[u8]>,
        width: u32,
        height: u32,
    ) -> bool {
        self.last_write = WriteEffect::Schedule;
        if address == LIGHTNING_GDI_REG_IRQ || address == LIGHTNING_GDI_REG_IRQ_ENABLE {
            if address == LIGHTNING_GDI_REG_IRQ {
                self.irq_pending &= !(value & LIGHTNING_GDI_IRQ_MASK);
            } else {
                self.irq_enabled = value & LIGHTNING_GDI_IRQ_MASK;
            }
            self.update_interrupt(address == LIGHTNING_GDI_REG_IRQ);
            self.last_write = WriteEffect::Interrupt;
            return true;
        }
        if self.mailbox && address == LIGHTNING_GDI_REG_COMMAND && value == LIGHTNING_GDI_FLUSH {
            self.released_sequence = self.controller.held();
            self.flush_requests = self.flush_requests.saturating_add(1);
            return true;
        }
        let before = self
            .controller
            .read(LIGHTNING_GDI_REG_ACCEPTED_SEQUENCE)
            .unwrap_or(0);
        if address == LIGHTNING_GDI_REG_COMMAND && value == LIGHTNING_GDI_RESET {
            self.cancel();
            return true;
        }
        let recognized = self.controller.write(address, value, bar4, width, height);
        let accepted = self
            .controller
            .read(LIGHTNING_GDI_REG_ACCEPTED_SEQUENCE)
            .unwrap_or(0);
        if recognized && accepted != before && accepted != 0 {
            self.paused = false;
            self.last_write = WriteEffect::Submit;
        }
        recognized
    }

    pub fn wake(&mut self, now: u64, refresh_millihz: u32) -> u64 {
        let write = self.last_write;
        self.last_write = WriteEffect::None;
        if !self.mailbox {
            return now;
        }
        if write == WriteEffect::Interrupt {
            return 0;
        }
        if write != WriteEffect::Submit {
            return now;
        }
        self.track_hold(now, refresh_millihz);
        if !self.hold_permitted(now, self.pump_ui_available, self.pump_clock_paced)
            || self.controller.needs_work_beyond_hold()
        {
            return now;
        }
        self.deferred_wakes = self.deferred_wakes.saturating_add(1);
        self.hold_wake(self.pump_clock_paced)
    }

    pub fn pump(&mut self, now: u64, refresh_millihz: u32, bar4: Option<&mut [u8]>) -> u64 {
        if self.failed {
            return 0;
        }
        let ui_available = unsafe { (self.ops.supported.unwrap())(self.opaque) };
        if !ui_available && !self.probed {
            return after(now, PROBE_RETRY_NS);
        }
        if !unsafe { (self.ops.make_current.unwrap())(self.opaque) } {
            if self.probed || self.preflight_ticket != 0 {
                self.fail(c"make_current", 0);
                return 0;
            }
            return after(now, PROBE_RETRY_NS);
        }
        if self.consumer_failure {
            self.fail(c"consumer_presentation", 0);
            return 0;
        }

        if !self.probed {
            if self.preflight_ticket == 0 {
                let (result, ticket) = self.gpu.initialize(1, 1);
                self.preflight_ticket = ticket;
                if result != LightningGdiGpuResult::Pending {
                    self.fail(c"preflight_initialize", result as u32);
                    return 0;
                }
            }
            let result = self.gpu.poll(self.preflight_ticket);
            if result == LightningGdiGpuResult::Pending {
                return after(now, ACTIVE_POLL_NS);
            }
            if result != LightningGdiGpuResult::Ready {
                self.fail(c"preflight_poll", result as u32);
                return 0;
            }
            let token = self.publication.as_mut().unwrap().prepare();
            if token != LightningGdiGpuResult::Ready {
                self.fail(c"preflight_share_token", token as u32);
                return 0;
            }
            let fence = self.publication.as_ref().unwrap().share_fence();
            let shared = unsafe { (self.ops.sharing.unwrap())(self.opaque, fence) };
            if !unsafe { (self.ops.make_current.unwrap())(self.opaque) } {
                self.fail(c"preflight_share_make_current", 0);
                return 0;
            }
            if !shared {
                self.fail(c"preflight_consumer_sharing", 0);
                return 0;
            }
            let reset = self.gpu.reset();
            if reset != LightningGdiGpuResult::Ready {
                self.fail(c"preflight_reset", reset as u32);
                return 0;
            }
            self.probed = true;
            self.controller.set_available(true);
        }

        let publication_status = self.publication.as_mut().unwrap().poll();
        if publication_status != LightningGdiGpuResult::Ready {
            self.fail(c"publication_poll", publication_status as u32);
            return 0;
        }
        if self.detach_requested && !self.detach() {
            return 0;
        }

        let clock_paced = self.consumer_paced();
        self.pump_ui_available = ui_available;
        self.pump_clock_paced = clock_paced;
        self.track_hold(now, refresh_millihz);
        let hold = self.hold_permitted(now, ui_available, clock_paced);
        let held = self.controller.held();
        if !hold
            && self.mailbox
            && held != 0
            && held == self.held_sequence
            && held != self.released_sequence
            && held != self.expired_sequence
            && now >= self.hold_until
            && !self.display_demand(now, clock_paced)
        {
            self.expired_sequence = held;
            self.hold_expired = self.hold_expired.saturating_add(1);
        }

        self.controller.pump_holding(&mut self.gpu, bar4, hold);
        self.observe_completion();

        let controller_status = self.controller.read(LIGHTNING_GDI_REG_STATUS).unwrap_or(0);
        if controller_status == LIGHTNING_GDI_LOST {
            let controller_result = self.controller.read(LIGHTNING_GDI_REG_RESULT).unwrap_or(0);
            let controller_flags = self.controller.read(LIGHTNING_GDI_REG_FLAGS).unwrap_or(0);
            if (controller_flags & LIGHTNING_GDI_FLAG_RESETTING) != 0
                && controller_result != LIGHTNING_GDI_GPU_FAILURE
            {
                return after(now, ACTIVE_POLL_NS);
            }
            self.fail(c"controller_pump", controller_result);
            return 0;
        }

        let publication_due = !self.paused && ui_available && self.display_demand(now, clock_paced);
        if publication_due
            && let Some(frame) = self.controller.frame()
            && self.publication.as_ref().unwrap().ready().is_none()
        {
            let result = self
                .publication
                .as_mut()
                .unwrap()
                .begin(&mut self.gpu, &frame);
            if !matches!(
                result,
                LightningGdiGpuResult::Pending | LightningGdiGpuResult::Busy
            ) {
                self.fail(c"publication_begin", result as u32);
                return 0;
            }
            if result == LightningGdiGpuResult::Pending && !self.controller.snapshot(&frame) {
                self.publication.as_mut().unwrap().cancel();
                self.fail(c"snapshot_receipt", 0);
                return 0;
            }
        }

        if publication_due
            && let Some((image, frame)) = self.publication.as_ref().unwrap().ready()
        {
            if !self.controller.snapshot_current(&frame) {
                self.publication.as_mut().unwrap().cancel();
                self.fail(c"stale_snapshot_before_ui", 0);
                return 0;
            }
            let mut fences = [core::ptr::null_mut(); LIGHTNING_GDI_PUBLICATION_CONSUMERS];
            let mut count = 0usize;
            let consumer_idx = self.begin_consumer(&frame);
            if self.consumer_failure {
                self.fail(c"presentation_serial_exhausted", 0);
                return 0;
            }
            let serial = consumer_idx.map_or(0, |i| self.consumer_frames[i].serial);
            let share_fence = self.publication.as_ref().unwrap().share_fence();
            let displayed = unsafe {
                (self.ops.publish.unwrap())(
                    self.opaque,
                    &image,
                    &frame,
                    share_fence,
                    fences.as_mut_ptr(),
                    fences.len(),
                    &mut count,
                    serial,
                )
            };
            if !unsafe { (self.ops.make_current.unwrap())(self.opaque) } {
                self.fail(c"publish_make_current", 0);
                return 0;
            }
            let valid_count = count <= fences.len();
            let committed = valid_count
                && self
                    .publication
                    .as_mut()
                    .unwrap()
                    .commit(&fences[..count], displayed);
            if !self.controller.published(&frame, committed) || !committed {
                let stage = if displayed {
                    if committed {
                        c"controller_publication_receipt"
                    } else {
                        c"publication_commit"
                    }
                } else {
                    c"ui_publish"
                };
                self.fail(stage, 0);
                return 0;
            }
            if let Some(idx) = consumer_idx {
                self.consumer_frames[idx].accepted = true;
                let cf = self.consumer_frames[idx];
                self.observe_consumer(cf);
                if self.consumer_failure {
                    self.fail(c"consumer_presentation", 0);
                    return 0;
                }
            }
            self.published_frames = self.published_frames.saturating_add(1);
            self.deadline =
                advance_deadline(self.deadline, now, refresh_period(refresh_millihz));
        }

        let holding = hold && self.controller.held() != 0;
        let controller_busy = if holding {
            self.controller.needs_work_beyond_hold()
        } else {
            self.controller.needs_work()
        };
        if controller_busy || self.publication.as_ref().unwrap().needs_poll() {
            return after(now, ACTIVE_POLL_NS);
        }
        if !ui_available {
            return after(now, PROBE_RETRY_NS);
        }
        if holding {
            return self.hold_wake(clock_paced);
        }
        if clock_paced && self.presentation_pending() {
            return 0;
        }
        if !self.paused && self.publication.as_ref().unwrap().ready().is_some() {
            return after(now, 1).max(self.deadline);
        }
        if !self.paused && self.controller.frame().is_some() {
            return if clock_paced || now >= self.deadline {
                after(now, ACTIVE_POLL_NS)
            } else {
                self.deadline
            };
        }
        0
    }

    pub fn diagnostics(&self) -> (LightningGdiGpuDiagnostics, u64) {
        let mut diag = self.gpu.diagnostics();
        if let Some(pub_pool) = self.publication.as_ref() {
            pub_pool.fill_diagnostics(&mut diag);
        }
        (diag, self.published_frames)
    }

    pub fn present_diagnostics(&self) -> LightningGdiPresentDiagnostics {
        let (replaceable, superseded) = self.controller.present_counts();
        LightningGdiPresentDiagnostics {
            replaceable,
            superseded,
            hold_expired: self.hold_expired,
            flush_requests: self.flush_requests,
            deferred_wakes: self.deferred_wakes,
            mailbox: self.mailbox,
        }
    }

    pub fn release(&mut self) -> bool {
        if !unsafe { (self.ops.make_current.unwrap())(self.opaque) }
            && (self.probed || self.preflight_ticket != 0)
        {
            return false;
        }
        if !self.detach() {
            return false;
        }
        if !self.controller.reset_complete() {
            self.controller.request_reset();
            self.controller.pump_holding(&mut self.gpu, None, false);
            if !self.controller.reset_complete() {
                return false;
            }
        }
        if self.gpu.reset() != LightningGdiGpuResult::Ready {
            return false;
        }
        if let Some(pub_pool) = self.publication.take()
            && let Err(retained) = pub_pool.delete_detached()
        {
            self.publication = Some(retained);
            return false;
        }
        self.interrupt_reset();
        if self.gpu.reset() != LightningGdiGpuResult::Ready {
            return false;
        }
        true
    }
}

// ── Concrete C ABI wrapper (`include/hw/lightning/lightning-gdi-runtime.h`) ─

#[cfg(feature = "opengl")]
pub struct LightningGdiRuntime {
    inner: GdiRuntime<crate::gdi_gpu::LightningGdiGpu, crate::gdi_publication::LightningGdiPublication>,
}

#[cfg(feature = "opengl")]
/// # Safety
/// `ops` must be non-null and valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_runtime_new(
    ops: *const LightningGdiUiOps,
    opaque: *mut c_void,
) -> *mut LightningGdiRuntime {
    let Some(ops) = (unsafe { ops.as_ref() }) else {
        return core::ptr::null_mut();
    };
    let gpu = crate::gdi_gpu::LightningGdiGpu::new();
    let publication = crate::gdi_publication::LightningGdiPublication::new();
    let Some(inner) = GdiRuntime::new(*ops, opaque, gpu, publication) else {
        return core::ptr::null_mut();
    };
    Box::into_raw(Box::new(LightningGdiRuntime { inner }))
}

#[cfg(feature = "opengl")]
/// # Safety
/// `runtime` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_runtime_set_external_lookup(
    runtime: *mut LightningGdiRuntime,
    lookup: LightningGdiExternalLookup,
    opaque: *mut c_void,
) {
    if let Some(rt) = unsafe { runtime.as_mut() } {
        rt.inner.set_external_lookup(lookup, opaque);
    }
}

#[cfg(feature = "opengl")]
/// # Safety
/// `runtime` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_runtime_set_mailbox(
    runtime: *mut LightningGdiRuntime,
    enabled: bool,
) {
    if let Some(rt) = unsafe { runtime.as_mut() } {
        rt.inner.set_mailbox(enabled);
    }
}

#[cfg(feature = "opengl")]
/// # Safety
/// `runtime` and `value` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_runtime_read(
    runtime: *const LightningGdiRuntime,
    address: u32,
    value: *mut u32,
) -> bool {
    let (Some(rt), Some(out)) = (unsafe { runtime.as_ref() }, unsafe { value.as_mut() }) else {
        return false;
    };
    let Some(v) = rt.inner.read(address) else {
        return false;
    };
    *out = v;
    true
}

#[cfg(feature = "opengl")]
/// # Safety
/// `bar4`, when non-null, must be readable for `bytes`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_runtime_write(
    runtime: *mut LightningGdiRuntime,
    address: u32,
    value: u32,
    bar4: *const u8,
    bytes: usize,
    width: u32,
    height: u32,
) -> bool {
    let Some(rt) = (unsafe { runtime.as_mut() }) else {
        return false;
    };
    let slice = if bar4.is_null() {
        None
    } else {
        Some(unsafe { core::slice::from_raw_parts(bar4, bytes) })
    };
    rt.inner.write(address, value, slice, width, height)
}

#[cfg(feature = "opengl")]
/// # Safety
/// `runtime` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_runtime_wake(
    runtime: *mut LightningGdiRuntime,
    now: u64,
    refresh_millihz: u32,
) -> u64 {
    let Some(rt) = (unsafe { runtime.as_mut() }) else {
        return 0;
    };
    rt.inner.wake(now, refresh_millihz)
}

#[cfg(feature = "opengl")]
/// # Safety
/// `bar4`, when non-null, must be writable for `bytes`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_runtime_pump(
    runtime: *mut LightningGdiRuntime,
    now: u64,
    refresh_millihz: u32,
    bar4: *mut u8,
    bytes: usize,
) -> u64 {
    let Some(rt) = (unsafe { runtime.as_mut() }) else {
        return 0;
    };
    let slice = if bar4.is_null() {
        None
    } else {
        Some(unsafe { core::slice::from_raw_parts_mut(bar4, bytes) })
    };
    rt.inner.pump(now, refresh_millihz, slice)
}

#[cfg(feature = "opengl")]
/// # Safety
/// `runtime` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_runtime_cancel(runtime: *mut LightningGdiRuntime) {
    if let Some(rt) = unsafe { runtime.as_mut() } {
        rt.inner.cancel();
    }
}

#[cfg(feature = "opengl")]
/// # Safety
/// `runtime` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_runtime_interrupt_reset(runtime: *mut LightningGdiRuntime) {
    if let Some(rt) = unsafe { runtime.as_mut() } {
        rt.inner.interrupt_reset();
    }
}

#[cfg(feature = "opengl")]
/// # Safety
/// `runtime` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_runtime_consumed(
    runtime: *mut LightningGdiRuntime,
    serial: u64,
    result: u32,
) {
    if let Some(rt) = unsafe { runtime.as_mut() } {
        rt.inner.consumed(serial, result);
    }
}

#[cfg(feature = "opengl")]
/// # Safety
/// Pointer arguments must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_runtime_diagnostics(
    runtime: *const LightningGdiRuntime,
    diagnostics: *mut LightningGdiGpuDiagnostics,
    published_frames: *mut u64,
) -> bool {
    let (Some(rt), Some(pub_out)) = (unsafe { runtime.as_ref() }, unsafe {
        published_frames.as_mut()
    }) else {
        return false;
    };
    let (diag, frames) = rt.inner.diagnostics();
    *pub_out = frames;
    if let Some(diag_out) = unsafe { diagnostics.as_mut() } {
        *diag_out = diag;
        true
    } else {
        false
    }
}

#[cfg(feature = "opengl")]
/// # Safety
/// Pointer arguments must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_runtime_present_diagnostics(
    runtime: *const LightningGdiRuntime,
    diagnostics: *mut LightningGdiPresentDiagnostics,
) -> bool {
    let (Some(rt), Some(out)) = (unsafe { runtime.as_ref() }, unsafe { diagnostics.as_mut() })
    else {
        return false;
    };
    *out = rt.inner.present_diagnostics();
    true
}

#[cfg(feature = "opengl")]
/// # Safety
/// `runtime` must be null or returned by `lightning_gdi_runtime_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_runtime_release(runtime: *mut LightningGdiRuntime) -> bool {
    let Some(rt) = (unsafe { runtime.as_mut() }) else {
        return true;
    };
    if !rt.inner.release() {
        return false;
    }
    unsafe { drop(Box::from_raw(runtime)) };
    true
}
