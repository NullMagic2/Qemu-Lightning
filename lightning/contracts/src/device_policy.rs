//! Module: lightning.contracts.device_policy
//! Purpose: `#![no_std]` deterministic device policy for `lightning-pci`:
//!          interrupt coalescing, POST takeover, GPU scanout slot ownership/retirement,
//!          cursor tracking, and BAR0 scanout register decoding.
//! Created: 2026-12-24
//! Architecture: Embedded as a `#[repr(C)]` POD value inside QEMU's `LightningState`;
//! zero heap allocations or OS calls so every transition is unit-testable without QEMU.

use crate::{memory, scanout, transport};

pub const GPU_IMAGE_SLOTS: usize = 64;

pub const DRM_FORMAT_XRGB8888: u32 = u32::from_le_bytes(*b"XR24");
pub const DRM_FORMAT_XBGR8888: u32 = u32::from_le_bytes(*b"XB24");

pub const FRAME_OWNER_NONE: u32 = 0;
pub const FRAME_OWNER_CPU: u32 = 1;
pub const FRAME_OWNER_GPU_COPY: u32 = 2;
pub const FRAME_OWNER_GDI: u32 = 3;

pub const GPU_ERR_OK: u32 = 0;
pub const GPU_ERR_NO_IMAGE: u32 = 1;
pub const GPU_ERR_WRONG_SIZE: u32 = 2;
pub const GPU_ERR_NO_CONTEXT: u32 = 3;
pub const GPU_ERR_NO_TEXTURE: u32 = 4;
pub const GPU_ERR_BAD_FRAMEBUFFER: u32 = 5;

pub const GPU_REG_REJECT: u32 = 0;
pub const GPU_REG_ALREADY_MATCHING: u32 = 1;
pub const GPU_REG_ALLOCATE_SLOT: u32 = 2;

pub const POST_DECISION_SKIP: u32 = 0;
pub const POST_DECISION_RETRY: u32 = 1;
pub const POST_DECISION_UNAVAILABLE: u32 = 2;
pub const POST_DECISION_PROCEED: u32 = 3;

// Bitmask of QEMU-side actions requested by BAR0 scanout register writes.
pub const DEV_ACT_NONE: u32 = 0;
pub const DEV_ACT_CANCEL_GDI: u32 = 1 << 0;
pub const DEV_ACT_CURSOR_CANVAS_OFF: u32 = 1 << 1;
pub const DEV_ACT_PRESENT: u32 = 1 << 2;
pub const DEV_ACT_DISABLE: u32 = 1 << 3;
pub const DEV_ACT_POST_SCHEDULE: u32 = 1 << 4;
pub const DEV_ACT_POST_CANCEL: u32 = 1 << 5;
pub const DEV_ACT_UPDATE_IRQ: u32 = 1 << 6;
pub const DEV_ACT_RETRIGGER_IRQ: u32 = 1 << 7;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct IrqAction {
    pub set_intx: bool,
    pub fire_msix: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct IrqPolicy {
    pub venus_irq: bool,
    pub gpu_irq: bool,
    pub gpu_irq_enabled: bool,
    pub gdi_irq: bool,
    pub irq_level: bool,
    pub msix_messages: u64,
}

impl IrqPolicy {
    pub const fn new() -> Self {
        Self {
            venus_irq: false,
            gpu_irq: false,
            gpu_irq_enabled: false,
            gdi_irq: false,
            irq_level: false,
            msix_messages: 0,
        }
    }

    pub fn combined_level(&self) -> bool {
        self.venus_irq || (self.gpu_irq && self.gpu_irq_enabled) || self.gdi_irq
    }

    /// Evaluate combined interrupt level and return INTx / MSI-X delivery actions.
    pub fn evaluate(&mut self, msix_enabled: bool, retrigger: bool) -> IrqAction {
        let level = self.combined_level();
        let rising = level && !self.irq_level;
        self.irq_level = level;
        if msix_enabled {
            let fire_msix = level && (rising || retrigger);
            if fire_msix {
                self.msix_messages = self.msix_messages.wrapping_add(1);
            }
            IrqAction {
                set_intx: false,
                fire_msix,
            }
        } else {
            IrqAction {
                set_intx: level,
                fire_msix: false,
            }
        }
    }

    pub fn reset(&mut self) {
        self.gpu_irq = false;
        self.gpu_irq_enabled = false;
        self.gdi_irq = false;
        self.irq_level = false;
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PostCapturePlan {
    pub decision: u32,
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub flip_gpu_copy: bool,
    pub clear: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PostPolicy {
    pub native_display: bool,
    pub post_clear: bool,
    pub post_takeover: bool,
    pub post_status: u32,
    pub post_width: u32,
    pub post_height: u32,
    pub frame_owner: u32,
    pub frame_width: u32,
    pub frame_height: u32,
}

impl PostPolicy {
    pub const fn new() -> Self {
        Self {
            native_display: false,
            post_clear: false,
            post_takeover: false,
            post_status: scanout::POST_IDLE,
            post_width: 0,
            post_height: 0,
            frame_owner: FRAME_OWNER_NONE,
            frame_width: 0,
            frame_height: 0,
        }
    }

    pub fn is_active(&self) -> bool {
        self.post_status == scanout::POST_READY || self.post_status == scanout::POST_CLEARED
    }

    pub fn blocks_native(&self) -> bool {
        self.is_active() && !self.post_takeover
    }

    pub fn on_new_frame(&mut self, owner: u32, width: u32, height: u32) {
        if self.is_active() {
            self.post_status = scanout::POST_IDLE;
        }
        self.frame_owner = owner;
        self.frame_width = width;
        self.frame_height = height;
    }

    pub fn on_command(&mut self, val: u32, post_capture_supported: bool) -> u32 {
        if !post_capture_supported {
            return DEV_ACT_NONE;
        }
        if (val == scanout::POST_CAPTURE || val == scanout::POST_CLEAR)
            && !self.is_active()
            && self.post_status != scanout::POST_QUEUED
        {
            self.post_clear = val == scanout::POST_CLEAR;
            self.post_status = scanout::POST_QUEUED;
            DEV_ACT_POST_SCHEDULE
        } else if val == scanout::POST_CANCEL && self.post_status == scanout::POST_QUEUED {
            self.post_status = scanout::POST_IDLE;
            DEV_ACT_POST_CANCEL
        } else if val == scanout::POST_TAKEOVER && self.is_active() {
            self.post_takeover = true;
            DEV_ACT_NONE
        } else {
            DEV_ACT_NONE
        }
    }

    pub fn on_capture_begin(&mut self, display_pending: bool, gpu_copy_busy: bool) -> PostCapturePlan {
        let mut plan = PostCapturePlan::default();
        if self.post_status != scanout::POST_QUEUED {
            plan.decision = POST_DECISION_SKIP;
            return plan;
        }
        if display_pending || gpu_copy_busy {
            self.post_status = scanout::POST_RETRY;
            plan.decision = POST_DECISION_RETRY;
            return plan;
        }
        self.post_status = scanout::POST_UNAVAILABLE;
        if !self.native_display || self.frame_owner == FRAME_OWNER_NONE {
            plan.decision = POST_DECISION_UNAVAILABLE;
            return plan;
        }
        let width = self.frame_width;
        let height = self.frame_height;
        if width > scanout::MAX_DIMENSION {
            plan.decision = POST_DECISION_UNAVAILABLE;
            return plan;
        }
        let pitch = width.saturating_mul(scanout::PIXEL_BYTES);
        if !scanout::valid_geometry(width, height, pitch, 0, memory::POST_BYTES) {
            plan.decision = POST_DECISION_UNAVAILABLE;
            return plan;
        }
        plan.decision = POST_DECISION_PROCEED;
        plan.width = width;
        plan.height = height;
        plan.pitch = pitch;
        plan.flip_gpu_copy = !self.post_clear && self.frame_owner == FRAME_OWNER_GPU_COPY;
        plan.clear = self.post_clear;
        plan
    }

    pub fn on_capture_complete(&mut self, width: u32, height: u32) {
        self.frame_owner = FRAME_OWNER_NONE;
        self.post_width = width;
        self.post_height = height;
        self.post_takeover = false;
        self.post_status = if self.post_clear {
            scanout::POST_CLEARED
        } else {
            scanout::POST_READY
        };
    }

    pub fn on_disable(&mut self) -> bool {
        if !self.is_active() {
            self.frame_owner = FRAME_OWNER_NONE;
            true
        } else {
            false
        }
    }

    pub fn reset(&mut self) {
        self.native_display = false;
        self.post_status = scanout::POST_IDLE;
        self.post_clear = false;
        self.post_takeover = false;
        self.post_width = 0;
        self.post_height = 0;
        self.frame_owner = FRAME_OWNER_NONE;
        self.frame_width = 0;
        self.frame_height = 0;
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GpuSlotMeta {
    pub occupied: bool,
    pub context: u64,
    pub resource: u64,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub offset: u32,
    pub fourcc: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GpuRegisterPlan {
    pub decision: u32,
    pub slot_index: u32,
    pub fourcc: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GpuSlotTable {
    pub slots: [GpuSlotMeta; GPU_IMAGE_SLOTS],
    pub live_count: u32,
    pub gpu_frames: u64,
    pub gpu_invalid_frames: u64,
    pub gpu_last_error: u64,
    pub gpu_retired_imports: u64,
    pub gpu_released_imports: u64,
    pub gpu_read_ns_last: u64,
    pub gpu_read_ns_max: u64,
    pub gpu_read_ns_total: u64,
}

impl Default for GpuSlotTable {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuSlotTable {
    pub const fn new() -> Self {
        Self {
            slots: [GpuSlotMeta {
                occupied: false,
                context: 0,
                resource: 0,
                width: 0,
                height: 0,
                stride: 0,
                offset: 0,
                fourcc: 0,
            }; GPU_IMAGE_SLOTS],
            live_count: 0,
            gpu_frames: 0,
            gpu_invalid_frames: 0,
            gpu_last_error: GPU_ERR_OK as u64,
            gpu_retired_imports: 0,
            gpu_released_imports: 0,
            gpu_read_ns_last: 0,
            gpu_read_ns_max: 0,
            gpu_read_ns_total: 0,
        }
    }

    pub fn map_scanout_fourcc(format: u32) -> Option<u32> {
        match format {
            transport::SCANOUT_BGRA8 => Some(DRM_FORMAT_XRGB8888),
            transport::SCANOUT_RGBA8 => Some(DRM_FORMAT_XBGR8888),
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn plan_register(
        &self,
        context: u64,
        resource: u64,
        width: u32,
        height: u32,
        stride: u32,
        offset: u32,
        format: u32,
        file_size: u64,
    ) -> GpuRegisterPlan {
        let mut plan = GpuRegisterPlan::default();
        if file_size == 0 || !scanout::valid_geometry(width, height, stride, offset, file_size) {
            return plan;
        }
        let Some(fourcc) = Self::map_scanout_fourcc(format) else {
            return plan;
        };
        let mut free_slot: Option<usize> = None;
        for (idx, slot) in self.slots.iter().enumerate() {
            if slot.occupied && slot.resource == resource && slot.context == context {
                if slot.width == width
                    && slot.height == height
                    && slot.stride == stride
                    && slot.offset == offset
                    && slot.fourcc == fourcc
                {
                    plan.decision = GPU_REG_ALREADY_MATCHING;
                    plan.slot_index = idx as u32;
                    plan.fourcc = fourcc;
                }
                return plan;
            }
            if !slot.occupied && free_slot.is_none() {
                free_slot = Some(idx);
            }
        }
        if let Some(idx) = free_slot {
            plan.decision = GPU_REG_ALLOCATE_SLOT;
            plan.slot_index = idx as u32;
            plan.fourcc = fourcc;
        }
        plan
    }

    #[allow(clippy::too_many_arguments)]
    pub fn commit_register(
        &mut self,
        slot_index: usize,
        context: u64,
        resource: u64,
        width: u32,
        height: u32,
        stride: u32,
        offset: u32,
        fourcc: u32,
    ) -> bool {
        let Some(slot) = self.slots.get_mut(slot_index) else {
            return false;
        };
        if slot.occupied {
            return false;
        }
        *slot = GpuSlotMeta {
            occupied: true,
            context,
            resource,
            width,
            height,
            stride,
            offset,
            fourcc,
        };
        self.live_count += 1;
        true
    }

    /// Match all occupied slots matching optional `context` / `resource` filters (0 = wildcard),
    /// clear their metadata, update `live_count`, and return matched slot indices in `out`.
    pub fn revoke(&mut self, context: u64, resource: u64, out: &mut [u32]) -> usize {
        let mut matched = 0usize;
        for (idx, slot) in self.slots.iter_mut().enumerate() {
            if slot.occupied
                && (context == 0 || slot.context == context)
                && (resource == 0 || slot.resource == resource)
            {
                slot.occupied = false;
                slot.context = 0;
                slot.resource = 0;
                slot.width = 0;
                slot.height = 0;
                slot.stride = 0;
                slot.offset = 0;
                slot.fourcc = 0;
                self.live_count = self.live_count.saturating_sub(1);
                if matched < out.len() {
                    out[matched] = idx as u32;
                }
                matched += 1;
            }
        }
        matched
    }

    /// Find an occupied slot by `resource` for GPU present and verify expected dimensions.
    pub fn lookup_present(
        &self,
        resource: u64,
        expected_width: u32,
        expected_height: u32,
    ) -> Result<usize, u32> {
        for (idx, slot) in self.slots.iter().enumerate() {
            if slot.occupied && slot.resource == resource {
                if slot.width == expected_width && slot.height == expected_height {
                    return Ok(idx);
                }
                return Err(GPU_ERR_WRONG_SIZE);
            }
        }
        Err(GPU_ERR_NO_IMAGE)
    }

    /// Find an occupied linear XRGB8888 slot matching a GDI external image descriptor.
    #[allow(clippy::too_many_arguments)]
    pub fn lookup_external_gdi(
        &self,
        context: u64,
        resource: u64,
        width: u32,
        height: u32,
        stride: u32,
        offset: u32,
    ) -> Option<usize> {
        for (idx, slot) in self.slots.iter().enumerate() {
            if slot.occupied && slot.context == context && slot.resource == resource {
                if slot.width == width
                    && slot.height == height
                    && slot.stride == stride
                    && slot.offset == offset
                    && slot.fourcc == DRM_FORMAT_XRGB8888
                {
                    return Some(idx);
                }
                return None;
            }
        }
        None
    }

    pub fn record_completion(&mut self, elapsed_ns: u64, active: bool) {
        self.gpu_read_ns_last = elapsed_ns;
        if elapsed_ns > self.gpu_read_ns_max {
            self.gpu_read_ns_max = elapsed_ns;
        }
        self.gpu_read_ns_total = self.gpu_read_ns_total.wrapping_add(elapsed_ns);
        if active {
            self.gpu_frames = self.gpu_frames.wrapping_add(1);
            self.gpu_last_error = GPU_ERR_OK as u64;
        }
    }

    pub fn record_invalid(&mut self, error_code: u32) {
        self.gpu_invalid_frames = self.gpu_invalid_frames.wrapping_add(1);
        self.gpu_last_error = error_code as u64;
    }

    pub fn record_retired(&mut self, count: u64) {
        self.gpu_retired_imports = self.gpu_retired_imports.wrapping_add(count);
    }

    pub fn record_released(&mut self, count: u64) {
        self.gpu_released_imports = self.gpu_released_imports.wrapping_add(count);
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CursorTracking {
    pub shown: bool,
    pub mouse_x: i32,
    pub mouse_y: i32,
    pub defines: u64,
    pub rejects: u64,
    pub moves: u64,
}

impl CursorTracking {
    pub fn on_presented(&mut self, x: i32, y: i32, enabled: bool) {
        self.shown = enabled;
        if enabled {
            self.mouse_x = x;
            self.mouse_y = y;
        }
    }

    pub fn on_detached(&mut self) {
        self.shown = false;
    }

    pub fn sync_diagnostics(&mut self, defines: u64, rejects: u64, moves: u64) {
        self.defines = defines;
        self.rejects = rejects;
        self.moves = moves;
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DevicePolicy {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub offset: u32,
    pub display_status: u32,
    pub gpu_resource: u64,
    pub cpu_frames: u64,
    pub irq: IrqPolicy,
    pub post: PostPolicy,
    pub gpu: GpuSlotTable,
    pub cursor: CursorTracking,
}

impl DevicePolicy {
    pub const fn new() -> Self {
        Self {
            width: 0,
            height: 0,
            stride: 0,
            offset: 0,
            display_status: scanout::IDLE,
            gpu_resource: 0,
            cpu_frames: 0,
            irq: IrqPolicy::new(),
            post: PostPolicy::new(),
            gpu: GpuSlotTable::new(),
            cursor: CursorTracking {
                shown: false,
                mouse_x: 0,
                mouse_y: 0,
                defines: 0,
                rejects: 0,
                moves: 0,
            },
        }
    }

    pub fn read_scanout_reg(
        &self,
        addr: u32,
        post_capture_supported: bool,
        gpu_scanout_enabled: bool,
    ) -> Option<u32> {
        let value = match addr {
            scanout::REG_MAGIC => scanout::MAGIC,
            scanout::REG_VERSION => scanout::VERSION,
            scanout::REG_WIDTH => self.width,
            scanout::REG_HEIGHT => self.height,
            scanout::REG_STRIDE => self.stride,
            scanout::REG_OFFSET => self.offset,
            scanout::REG_STATUS => self.display_status,
            scanout::REG_CAPABILITIES => {
                scanout::CURSOR_PLANE
                    | scanout::S3_PRESERVE
                    | if post_capture_supported {
                        scanout::POST_LINEAR
                    } else {
                        0
                    }
                    | if gpu_scanout_enabled {
                        scanout::GPU_IMAGE | scanout::GPU_INTERRUPT
                    } else {
                        0
                    }
            }
            scanout::REG_POST_STATUS => self.post.post_status,
            scanout::REG_POST_WIDTH => {
                if self.post.is_active() {
                    self.post.post_width
                } else {
                    0
                }
            }
            scanout::REG_POST_HEIGHT => {
                if self.post.is_active() {
                    self.post.post_height
                } else {
                    0
                }
            }
            scanout::REG_IRQ => {
                if self.irq.gpu_irq {
                    scanout::GPU_COMPLETED
                } else {
                    0
                }
            }
            scanout::REG_IRQ_ENABLE => u32::from(self.irq.gpu_irq_enabled),
            scanout::REG_RESOURCE_LO => self.gpu_resource as u32,
            scanout::REG_RESOURCE_HI => (self.gpu_resource >> transport::PACKED_WORD_SHIFT) as u32,
            _ => return None,
        };
        Some(value)
    }

    /// Decode a BAR0 scanout register write and return `(handled, action_bitmask)`.
    pub fn write_scanout_reg(
        &mut self,
        addr: u32,
        val: u32,
        post_capture_supported: bool,
    ) -> (bool, u32) {
        let actions = match addr {
            scanout::REG_POST_COMMAND => self.post.on_command(val, post_capture_supported),
            scanout::REG_WIDTH => {
                let mut act = DEV_ACT_NONE;
                if self.width != val {
                    act |= DEV_ACT_CANCEL_GDI | DEV_ACT_CURSOR_CANVAS_OFF;
                }
                self.width = val;
                act
            }
            scanout::REG_HEIGHT => {
                let mut act = DEV_ACT_NONE;
                if self.height != val {
                    act |= DEV_ACT_CANCEL_GDI | DEV_ACT_CURSOR_CANVAS_OFF;
                }
                self.height = val;
                act
            }
            scanout::REG_STRIDE => {
                let act = if self.stride != val {
                    DEV_ACT_CANCEL_GDI
                } else {
                    DEV_ACT_NONE
                };
                self.stride = val;
                act
            }
            scanout::REG_OFFSET => {
                let act = if self.offset != val {
                    DEV_ACT_CANCEL_GDI
                } else {
                    DEV_ACT_NONE
                };
                self.offset = val;
                act
            }
            scanout::REG_RESOURCE_LO => {
                self.gpu_resource = (self.gpu_resource & !0xffff_ffffu64) | u64::from(val);
                DEV_ACT_NONE
            }
            scanout::REG_RESOURCE_HI => {
                self.gpu_resource = (self.gpu_resource & 0xffff_ffffu64)
                    | (u64::from(val) << transport::PACKED_WORD_SHIFT);
                DEV_ACT_NONE
            }
            scanout::REG_COMMAND => {
                if val == scanout::PRESENT {
                    DEV_ACT_PRESENT
                } else if val == scanout::DISABLE {
                    DEV_ACT_DISABLE
                } else {
                    self.display_status = scanout::INVALID;
                    DEV_ACT_NONE
                }
            }
            scanout::REG_IRQ => {
                if (val & scanout::GPU_COMPLETED) != 0 {
                    self.irq.gpu_irq = false;
                }
                DEV_ACT_UPDATE_IRQ | DEV_ACT_RETRIGGER_IRQ
            }
            scanout::REG_IRQ_ENABLE => {
                self.irq.gpu_irq_enabled = (val & scanout::GPU_COMPLETED) != 0;
                DEV_ACT_UPDATE_IRQ
            }
            _ => return (false, DEV_ACT_NONE),
        };
        (true, actions)
    }

    pub fn reset_non_wakeup(&mut self) {
        self.post.reset();
        self.width = 0;
        self.height = 0;
        self.stride = 0;
        self.offset = 0;
        self.display_status = scanout::IDLE;
        self.gpu_resource = 0;
        self.irq.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn irq_policy_coalesces_intx_and_msix_edges_and_retriggers() {
        let mut irq = IrqPolicy::new();
        // Disabled GPU IRQ must not assert.
        irq.gpu_irq = true;
        assert_eq!(irq.evaluate(false, false), IrqAction { set_intx: false, fire_msix: false });

        // Enabling GPU IRQ asserts INTx.
        irq.gpu_irq_enabled = true;
        assert_eq!(irq.evaluate(false, false), IrqAction { set_intx: true, fire_msix: false });

        // Switching to MSI-X with retrigger drops INTx and sends one MSI-X pulse.
        assert_eq!(irq.evaluate(true, true), IrqAction { set_intx: false, fire_msix: true });
        assert_eq!(irq.msix_messages, 1);

        // Additional source while already high does NOT re-pulse MSI-X unless retriggered.
        irq.venus_irq = true;
        assert_eq!(irq.evaluate(true, false), IrqAction { set_intx: false, fire_msix: false });
        assert_eq!(irq.msix_messages, 1);

        // Acknowledging GPU while Venus remains asserted re-pulses MSI-X.
        irq.gpu_irq = false;
        assert_eq!(irq.evaluate(true, true), IrqAction { set_intx: false, fire_msix: true });
        assert_eq!(irq.msix_messages, 2);

        // Clearing Venus drops level; next rising edge pulses MSI-X again.
        irq.venus_irq = false;
        assert_eq!(irq.evaluate(true, true), IrqAction { set_intx: false, fire_msix: false });
        irq.gdi_irq = true;
        assert_eq!(irq.evaluate(true, false), IrqAction { set_intx: false, fire_msix: true });
        assert_eq!(irq.msix_messages, 3);
    }

    #[test]
    fn post_takeover_lifecycle_and_busy_retry() {
        let mut post = PostPolicy::new();
        post.native_display = true;
        post.on_new_frame(FRAME_OWNER_GPU_COPY, 1920, 1080);

        // Queue POST capture.
        assert_eq!(post.on_command(scanout::POST_CAPTURE, true), DEV_ACT_POST_SCHEDULE);
        assert_eq!(post.post_status, scanout::POST_QUEUED);

        // Busy GPU copy fence triggers RETRY; guest can re-queue.
        let retry = post.on_capture_begin(false, true);
        assert_eq!(retry.decision, POST_DECISION_RETRY);
        assert_eq!(post.post_status, scanout::POST_RETRY);

        // Re-queue and proceed once idle.
        assert_eq!(post.on_command(scanout::POST_CAPTURE, true), DEV_ACT_POST_SCHEDULE);
        let plan = post.on_capture_begin(false, false);
        assert_eq!(plan.decision, POST_DECISION_PROCEED);
        assert_eq!((plan.width, plan.height, plan.pitch), (1920, 1080, 1920 * 4));
        assert!(plan.flip_gpu_copy && !plan.clear);

        post.on_capture_complete(plan.width, plan.height);
        assert!(post.is_active());
        assert!(post.blocks_native());
        // Disable while POST is active preserves POST ownership (returns false = don't blank).
        assert!(!post.on_disable());

        // Takeover unblocks native presents; first native frame returns POST to IDLE.
        assert_eq!(post.on_command(scanout::POST_TAKEOVER, true), DEV_ACT_NONE);
        assert!(post.is_active() && !post.blocks_native());
        post.on_new_frame(FRAME_OWNER_CPU, 1280, 720);
        assert!(!post.is_active());
        assert_eq!(post.post_status, scanout::POST_IDLE);
        assert_eq!(post.frame_owner, FRAME_OWNER_CPU);
    }

    #[test]
    fn gpu_slot_table_registration_lookup_and_revocation() {
        let mut table = GpuSlotTable::new();
        let stride = 1920 * 4;
        let size = (stride as u64) * 1080;

        // Invalid format rejected.
        assert_eq!(
            table.plan_register(1, 10, 1920, 1080, stride, 0, 99, size).decision,
            GPU_REG_REJECT
        );

        // Allocate slot 0 for (ctx=1, res=10).
        let plan = table.plan_register(1, 10, 1920, 1080, stride, 0, transport::SCANOUT_BGRA8, size);
        assert_eq!(plan.decision, GPU_REG_ALLOCATE_SLOT);
        assert_eq!(plan.slot_index, 0);
        assert_eq!(plan.fourcc, DRM_FORMAT_XRGB8888);
        assert!(table.commit_register(0, 1, 10, 1920, 1080, stride, 0, plan.fourcc));
        assert_eq!(table.live_count, 1);

        // Idempotent re-register matches; mismatched geometry rejects.
        assert_eq!(
            table.plan_register(1, 10, 1920, 1080, stride, 0, transport::SCANOUT_BGRA8, size).decision,
            GPU_REG_ALREADY_MATCHING
        );
        assert_eq!(
            table.plan_register(1, 10, 1280, 720, 1280 * 4, 0, transport::SCANOUT_BGRA8, size).decision,
            GPU_REG_REJECT
        );

        // Lookup for present and GDI external image.
        assert_eq!(table.lookup_present(10, 1920, 1080), Ok(0));
        assert_eq!(table.lookup_present(10, 1280, 720), Err(GPU_ERR_WRONG_SIZE));
        assert_eq!(table.lookup_present(999, 1920, 1080), Err(GPU_ERR_NO_IMAGE));
        assert_eq!(table.lookup_external_gdi(1, 10, 1920, 1080, stride, 0), Some(0));

        // Second slot in another context; revoke by context only clears ctx=1.
        assert!(table.commit_register(1, 2, 20, 640, 480, 640 * 4, 0, DRM_FORMAT_XBGR8888));
        assert_eq!(table.live_count, 2);
        let mut revoked = [0u32; GPU_IMAGE_SLOTS];
        let count = table.revoke(1, 0, &mut revoked);
        assert_eq!(count, 1);
        assert_eq!(revoked[0], 0);
        assert_eq!(table.live_count, 1);

        // Wildcard revoke clears remaining slot.
        assert_eq!(table.revoke(0, 0, &mut revoked), 1);
        assert_eq!(revoked[0], 1);
        assert_eq!(table.live_count, 0);
    }

    #[test]
    fn bar0_scanout_register_reads_writes_and_cursor_tracking() {
        let mut dev = DevicePolicy::new();
        assert_eq!(dev.read_scanout_reg(scanout::REG_MAGIC, true, true), Some(scanout::MAGIC));
        assert_eq!(
            dev.read_scanout_reg(scanout::REG_CAPABILITIES, true, true),
            Some(
                scanout::CURSOR_PLANE
                    | scanout::S3_PRESERVE
                    | scanout::POST_LINEAR
                    | scanout::GPU_IMAGE
                    | scanout::GPU_INTERRUPT
            )
        );

        let (handled, act) = dev.write_scanout_reg(scanout::REG_WIDTH, 1920, true);
        assert!(handled && act == (DEV_ACT_CANCEL_GDI | DEV_ACT_CURSOR_CANVAS_OFF));
        // Writing identical width is a no-op side-effect wise.
        assert_eq!(dev.write_scanout_reg(scanout::REG_WIDTH, 1920, true), (true, DEV_ACT_NONE));

        // 64-bit GPU resource packing across LO/HI.
        dev.write_scanout_reg(scanout::REG_RESOURCE_LO, 0xdead_beef, true);
        dev.write_scanout_reg(scanout::REG_RESOURCE_HI, 0x0000_0042, true);
        assert_eq!(dev.gpu_resource, 0x0000_0042_dead_beef);
        assert_eq!(dev.read_scanout_reg(scanout::REG_RESOURCE_LO, true, true), Some(0xdead_beef));
        assert_eq!(dev.read_scanout_reg(scanout::REG_RESOURCE_HI, true, true), Some(0x42));

        // Cursor state updates.
        dev.cursor.on_presented(320, 240, true);
        assert!(dev.cursor.shown && dev.cursor.mouse_x == 320 && dev.cursor.mouse_y == 240);
        dev.cursor.on_detached();
        assert!(!dev.cursor.shown);
        assert_eq!((dev.cursor.mouse_x, dev.cursor.mouse_y), (320, 240));
    }
}
