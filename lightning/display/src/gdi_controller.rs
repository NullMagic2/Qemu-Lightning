//! Module: lightning.display.gdi_controller
//! Purpose: Bounded GDI command snapshot queue, FIFO completion, fill batching, and present mailbox.
//! Created: 2026-12-25

use crate::gdi_damage::{DamageRegion, batch_covers};
use crate::gdi_protocol::{
    CanvasState, Command, FillBatch, GdiStatus, LeasePhase, Mode, TransferLease, decode_command,
    metadata_size, read_u32_le, source_surface, target_surface,
};
use crate::types::{
    LIGHTNING_GDI_ACCEPTED, LIGHTNING_GDI_BEGIN_GROUP, LIGHTNING_GDI_BIND,
    LIGHTNING_GDI_BLEND_UPLOAD, LIGHTNING_GDI_CAPABILITIES, LIGHTNING_GDI_CAP_EXTERNAL_IMAGE,
    LIGHTNING_GDI_CAP_EXTERNAL_MAILBOX, LIGHTNING_GDI_COMMAND_BYTES, LIGHTNING_GDI_COPY,
    LIGHTNING_GDI_END_GROUP, LIGHTNING_GDI_EXTERNAL_IMAGE, LIGHTNING_GDI_EXTERNAL_REPLACEABLE,
    LIGHTNING_GDI_FENCE, LIGHTNING_GDI_FILL, LIGHTNING_GDI_FLAG_POISONED, LIGHTNING_GDI_FLAG_READY,
    LIGHTNING_GDI_FLAG_RESETTING, LIGHTNING_GDI_FLAG_RETIRED, LIGHTNING_GDI_GPU_FAILURE,
    LIGHTNING_GDI_GRADIENT, LIGHTNING_GDI_IDLE, LIGHTNING_GDI_LOST, LIGHTNING_GDI_MAGIC,
    LIGHTNING_GDI_MAX_METADATA_BYTES, LIGHTNING_GDI_MAX_PENDING_FENCES,
    LIGHTNING_GDI_MAX_PENDING_PIXEL_BYTES, LIGHTNING_GDI_MAX_PIXEL_BYTES, LIGHTNING_GDI_MAX_RECTS,
    LIGHTNING_GDI_OK, LIGHTNING_GDI_PIXEL_OFFSET, LIGHTNING_GDI_RASTER, LIGHTNING_GDI_READBACK,
    LIGHTNING_GDI_REG_ACCEPTED_SEQUENCE, LIGHTNING_GDI_REG_CANVAS_REVISION,
    LIGHTNING_GDI_REG_CAPABILITIES, LIGHTNING_GDI_REG_COMMAND,
    LIGHTNING_GDI_REG_COMPLETED_SEQUENCE, LIGHTNING_GDI_REG_EPOCH, LIGHTNING_GDI_REG_FLAGS,
    LIGHTNING_GDI_REG_HEIGHT, LIGHTNING_GDI_REG_MAGIC, LIGHTNING_GDI_REG_MAX_PIXEL_BYTES,
    LIGHTNING_GDI_REG_MODE_GENERATION, LIGHTNING_GDI_REG_PUBLISHED_EPOCH,
    LIGHTNING_GDI_REG_PUBLISHED_MODE_GENERATION, LIGHTNING_GDI_REG_PUBLISHED_SEQUENCE,
    LIGHTNING_GDI_REG_READBACK_SEQUENCE, LIGHTNING_GDI_REG_RESET_GENERATION,
    LIGHTNING_GDI_REG_RESULT, LIGHTNING_GDI_REG_STATUS, LIGHTNING_GDI_REG_TRANSFER_BYTES,
    LIGHTNING_GDI_REG_VERSION, LIGHTNING_GDI_REG_WIDTH, LIGHTNING_GDI_REJECTED,
    LIGHTNING_GDI_RESET, LIGHTNING_GDI_ROP3, LIGHTNING_GDI_ROP_SOURCE_UPLOAD, LIGHTNING_GDI_SUBMIT,
    LIGHTNING_GDI_SURFACE_CREATE, LIGHTNING_GDI_SURFACE_DESTROY, LIGHTNING_GDI_TRANSFER_BYTES,
    LIGHTNING_GDI_TRANSFER_OFFSET, LIGHTNING_GDI_UPLOAD, LIGHTNING_GDI_VERSION,
    LightningDisplayRect, LightningGdiCommand, LightningGdiExternalImage,
    LightningGdiExternalLookup, LightningGdiFrame, LightningGdiGpuDiagnostics,
    LightningGdiGpuResult, LightningGdiGradientOperands, LightningGdiRasterOperands,
};
use core::ffi::c_void;

const PUMP_BUDGET: u32 = 8;

/// Trait implemented by the real GL backend (`LightningGdiGpu`) and in-memory test mocks.
pub trait GdiGpuOps {
    fn set_external_lookup(&mut self, lookup: LightningGdiExternalLookup, opaque: *mut c_void);
    fn initialize(&mut self, width: u32, height: u32) -> (LightningGdiGpuResult, u64);
    fn select(&mut self, target: u32, source: u32) -> bool;
    fn surface_create(
        &mut self,
        surface: u32,
        width: u32,
        height: u32,
    ) -> (LightningGdiGpuResult, u64);
    fn surface_destroy(&mut self, surface: u32) -> (LightningGdiGpuResult, u64);
    fn fill(
        &mut self,
        destination: LightningDisplayRect,
        clips: &[LightningDisplayRect],
        bgra: u32,
    ) -> (LightningGdiGpuResult, u64);
    fn copy(
        &mut self,
        destination: LightningDisplayRect,
        source_x: u32,
        source_y: u32,
        clips: &[LightningDisplayRect],
    ) -> (LightningGdiGpuResult, u64);
    fn external_image(
        &mut self,
        destination: LightningDisplayRect,
        source_x: u32,
        source_y: u32,
        clips: &[LightningDisplayRect],
        image: &LightningGdiExternalImage,
    ) -> (LightningGdiGpuResult, u64);
    fn upload(
        &mut self,
        destination: LightningDisplayRect,
        clips: &[LightningDisplayRect],
        pixels: &[u8],
    ) -> (LightningGdiGpuResult, u64);
    fn blend(
        &mut self,
        destination: LightningDisplayRect,
        clips: &[LightningDisplayRect],
        pixels: &[u8],
        alpha: u32,
        flags: u32,
    ) -> (LightningGdiGpuResult, u64);
    #[allow(clippy::too_many_arguments)]
    fn rop3(
        &mut self,
        destination: LightningDisplayRect,
        clips: &[LightningDisplayRect],
        source_x: u32,
        source_y: u32,
        pixels: &[u8],
        source_flags: u32,
        pattern_bgra: u32,
        table: u32,
    ) -> (LightningGdiGpuResult, u64);
    fn raster(
        &mut self,
        destination: LightningDisplayRect,
        clips: &[LightningDisplayRect],
        operands: &LightningGdiRasterOperands,
        payload: &[u8],
    ) -> (LightningGdiGpuResult, u64);
    fn gradient(
        &mut self,
        destination: LightningDisplayRect,
        clips: &[LightningDisplayRect],
        operands: &LightningGdiGradientOperands,
    ) -> (LightningGdiGpuResult, u64);
    fn readback_begin(&mut self, rect: LightningDisplayRect) -> (LightningGdiGpuResult, u64);
    fn readback_copy(&mut self, ticket: u64, output: &mut [u8]) -> LightningGdiGpuResult;
    fn checkpoint(&mut self) -> (LightningGdiGpuResult, u64);
    fn poll(&mut self, ticket: u64) -> LightningGdiGpuResult;
    fn reset(&mut self) -> LightningGdiGpuResult;
    fn diagnostics(&self) -> LightningGdiGpuDiagnostics;
}

#[derive(Default)]
struct QueuedCommand {
    command: Command,
    pixels: Vec<u8>,
    retained_bytes: u32,
    owner_ticket: u64,
    gpu_ticket: u64,
    submitted: bool,
    superseded: bool,
}

fn valid_window(bytes: usize) -> bool {
    LIGHTNING_GDI_TRANSFER_OFFSET <= bytes
        && LIGHTNING_GDI_TRANSFER_BYTES <= bytes - LIGHTNING_GDI_TRANSFER_OFFSET
}

fn is_mutation(opcode: u32) -> bool {
    matches!(
        opcode,
        LIGHTNING_GDI_FILL
            | LIGHTNING_GDI_COPY
            | LIGHTNING_GDI_UPLOAD
            | LIGHTNING_GDI_BLEND_UPLOAD
            | LIGHTNING_GDI_ROP3
            | LIGHTNING_GDI_RASTER
            | LIGHTNING_GDI_GRADIENT
            | LIGHTNING_GDI_EXTERNAL_IMAGE
    )
}

fn is_replaceable(header: &LightningGdiCommand) -> bool {
    header.opcode == LIGHTNING_GDI_EXTERNAL_IMAGE
        && (header.flags & LIGHTNING_GDI_EXTERNAL_REPLACEABLE) != 0
}

fn same_frame(a: &LightningGdiFrame, b: &LightningGdiFrame) -> bool {
    if a.mode_generation != b.mode_generation
        || a.epoch != b.epoch
        || a.revision != b.revision
        || a.width != b.width
        || a.height != b.height
        || a.damage != b.damage
        || a.damage_count != b.damage_count
        || a.damage_count as usize > LIGHTNING_GDI_MAX_RECTS
    {
        return false;
    }
    a.damage_rects[..a.damage_count as usize] == b.damage_rects[..b.damage_count as usize]
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Retirement {
    Retired,
    Waiting,
    Failed,
}

pub struct LightningGdiController {
    state: CanvasState,
    window: TransferLease,
    commands: [QueuedCommand; LIGHTNING_GDI_MAX_PENDING_FENCES],
    head: usize,
    count: usize,
    retained_bytes: u32,
    status: u32,
    result: u32,
    reset_generation: u32,
    readback_sequence: u32,
    readback_mode: Mode,
    published: LightningGdiFrame,
    damage: DamageRegion,
    snapshot: LightningGdiFrame,
    snapshot_in_flight: bool,
    available: bool,
    external_available: bool,
    mailbox: bool,
    reset_requested: bool,
    retired: bool,
    replaceable_presents: u64,
    superseded_presents: u64,
}

impl Default for LightningGdiController {
    fn default() -> Self {
        Self::new()
    }
}

impl LightningGdiController {
    pub fn new() -> Self {
        Self {
            state: CanvasState::default(),
            window: TransferLease::default(),
            commands: core::array::from_fn(|_| QueuedCommand::default()),
            head: 0,
            count: 0,
            retained_bytes: 0,
            status: LIGHTNING_GDI_IDLE,
            result: LIGHTNING_GDI_OK,
            reset_generation: 1,
            readback_sequence: 0,
            readback_mode: Mode::default(),
            published: LightningGdiFrame::default(),
            damage: DamageRegion::default(),
            snapshot: LightningGdiFrame::default(),
            snapshot_in_flight: false,
            available: false,
            external_available: false,
            mailbox: false,
            reset_requested: false,
            retired: true,
            replaceable_presents: 0,
            superseded_presents: 0,
        }
    }

    fn reject(&mut self, reason: GdiStatus) {
        self.result = reason as u32;
        self.status = if self.state.poisoned() {
            LIGHTNING_GDI_LOST
        } else {
            LIGHTNING_GDI_REJECTED
        };
    }

    fn lost(&mut self) {
        self.available = false;
        self.state.poison();
        self.window.uncertain();
        self.status = LIGHTNING_GDI_LOST;
        self.result = LIGHTNING_GDI_GPU_FAILURE;
        self.retired = false;
    }

    fn clear_retired(&mut self) {
        for cmd in &mut self.commands {
            *cmd = QueuedCommand::default();
        }
        self.state.retire_after_backend_release();
        self.window.retire_after_backend_release();
        self.head = 0;
        self.count = 0;
        self.retained_bytes = 0;
        self.readback_sequence = 0;
        self.readback_mode = Mode::default();
        self.published = LightningGdiFrame::default();
        self.damage = DamageRegion::default();
        self.snapshot = LightningGdiFrame::default();
        self.snapshot_in_flight = false;
        self.reset_requested = false;
        if self.reset_generation == u32::MAX {
            self.lost();
            return;
        }
        self.reset_generation += 1;
        self.status = LIGHTNING_GDI_IDLE;
        self.result = LIGHTNING_GDI_OK;
        self.retired = true;
    }

    fn retire_front<G: GdiGpuOps>(
        &mut self,
        gpu: Option<&mut G>,
        mut bar4: Option<&mut [u8]>,
    ) -> Retirement {
        if self.count == 0 {
            return Retirement::Waiting;
        }
        let head = self.head;
        let submitted = self.commands[head].submitted;
        let superseded = self.commands[head].superseded;
        if !submitted || (!superseded && gpu.is_none()) {
            return Retirement::Waiting;
        }
        let header = self.commands[head].command.header;
        let owner_ticket = self.commands[head].owner_ticket;
        let gpu_ticket = self.commands[head].gpu_ticket;

        let completion = if superseded {
            LightningGdiGpuResult::Ready
        } else if header.opcode == LIGHTNING_GDI_READBACK {
            let Some(buf) = bar4.as_deref_mut() else {
                self.lost();
                return Retirement::Failed;
            };
            if !valid_window(buf.len()) {
                self.lost();
                return Retirement::Failed;
            }
            let start = LIGHTNING_GDI_TRANSFER_OFFSET + LIGHTNING_GDI_PIXEL_OFFSET;
            let end = start + LIGHTNING_GDI_MAX_PIXEL_BYTES as usize;
            gpu.unwrap().readback_copy(gpu_ticket, &mut buf[start..end])
        } else {
            gpu.unwrap().poll(gpu_ticket)
        };

        if matches!(
            completion,
            LightningGdiGpuResult::Pending | LightningGdiGpuResult::Busy
        ) {
            return Retirement::Waiting;
        }
        if completion != LightningGdiGpuResult::Ready
            || self.state.completed(header.sequence, owner_ticket) != GdiStatus::Validated
        {
            self.lost();
            return Retirement::Failed;
        }

        if is_mutation(header.opcode) && !superseded && target_surface(header.surfaces) == 0 {
            let clips = &self.commands[head].command.clips[..header.clip_count as usize];
            if !self.damage.add_batch(header.destination, clips) {
                self.lost();
                return Retirement::Failed;
            }
        }
        if header.opcode == LIGHTNING_GDI_READBACK {
            self.readback_mode = self.state.mode();
            self.readback_sequence = header.sequence;
            if !self.window.completed(self.readback_mode, header.sequence) {
                self.lost();
                return Retirement::Failed;
            }
        }

        self.commands[head] = QueuedCommand::default();
        self.head = (head + 1) % LIGHTNING_GDI_MAX_PENDING_FENCES;
        self.count -= 1;
        Retirement::Retired
    }

    fn supersede(&mut self) {
        if self.count < 2 {
            return;
        }
        let prev_idx = (self.head + self.count - 2) % LIGHTNING_GDI_MAX_PENDING_FENCES;
        let latest_idx = (self.head + self.count - 1) % LIGHTNING_GDI_MAX_PENDING_FENCES;
        let mode = self.state.mode();
        let older = self.commands[prev_idx].command.header;
        let newer = self.commands[latest_idx].command.header;
        if self.commands[prev_idx].submitted
            || !is_replaceable(&older)
            || !batch_covers(
                mode.width,
                mode.height,
                newer.destination,
                &self.commands[latest_idx].command.clips[..newer.clip_count as usize],
                older.destination,
                &self.commands[prev_idx].command.clips[..older.clip_count as usize],
            )
        {
            return;
        }

        self.commands[prev_idx].submitted = true;
        self.commands[prev_idx].superseded = true;
        self.superseded_presents += 1;

        while self.count != 0 && self.commands[self.head].superseded {
            if self.retire_front::<NoopGpu>(None, None) != Retirement::Retired {
                break;
            }
        }
    }

    fn submit(&mut self, bar4: Option<&[u8]>, actual_width: u32, actual_height: u32) {
        if !self.available || self.reset_requested || self.state.poisoned() {
            self.reject(if self.state.poisoned() {
                GdiStatus::GpuFailure
            } else {
                GdiStatus::NotReady
            });
            return;
        }
        let Some(bar4) = bar4 else {
            self.reject(GdiStatus::BadPacket);
            return;
        };
        if !valid_window(bar4.len()) {
            self.reject(GdiStatus::BadPacket);
            return;
        }
        if self.window.phase() == LeasePhase::ReadbackReady
            && !self
                .window
                .copied(self.readback_mode, self.readback_sequence)
        {
            self.lost();
            return;
        }
        if self.window.phase() != LeasePhase::Free
            || self.count == LIGHTNING_GDI_MAX_PENDING_FENCES
        {
            self.reject(GdiStatus::Busy);
            return;
        }

        let transfer = &bar4[LIGHTNING_GDI_TRANSFER_OFFSET
            ..LIGHTNING_GDI_TRANSFER_OFFSET + LIGHTNING_GDI_TRANSFER_BYTES];
        let mut metadata = [0u8; LIGHTNING_GDI_MAX_METADATA_BYTES];
        metadata[..LIGHTNING_GDI_COMMAND_BYTES]
            .copy_from_slice(&transfer[..LIGHTNING_GDI_COMMAND_BYTES]);

        let opcode = read_u32_le(&metadata, 8).unwrap_or(0);
        let clip_count = read_u32_le(&metadata, 64).unwrap_or(u32::MAX);
        let metadata_bytes = read_u32_le(&metadata, 88).unwrap_or(0);
        let Some(expected_metadata) = metadata_size(opcode, clip_count) else {
            self.reject(GdiStatus::BadPacket);
            return;
        };
        if metadata_bytes != expected_metadata {
            self.reject(GdiStatus::BadPacket);
            return;
        }
        let meta_len = metadata_bytes as usize;
        metadata[LIGHTNING_GDI_COMMAND_BYTES..meta_len]
            .copy_from_slice(&transfer[LIGHTNING_GDI_COMMAND_BYTES..meta_len]);

        let command = match decode_command(&metadata[..meta_len]) {
            Ok(cmd) => cmd,
            Err(status) => {
                self.reject(status);
                return;
            }
        };
        let packet = command.header;
        if packet.opcode == LIGHTNING_GDI_EXTERNAL_IMAGE
            && (!self.external_available || (is_replaceable(&packet) && !self.mailbox))
        {
            self.reject(GdiStatus::Unsupported);
            return;
        }

        let mut candidate = self.state;
        if packet.opcode == LIGHTNING_GDI_BIND {
            if !self.retired {
                self.reject(GdiStatus::Busy);
                return;
            }
            if packet.destination.x != 0
                || packet.destination.y != 0
                || packet.destination.width != actual_width
                || packet.destination.height != actual_height
            {
                self.reject(GdiStatus::StaleMode);
                return;
            }
            let configured = candidate.configure(Mode {
                generation: packet.mode_generation,
                epoch: packet.epoch,
                width: actual_width,
                height: actual_height,
            });
            if configured != GdiStatus::Validated {
                self.reject(configured);
                return;
            }
        }

        let validated = candidate.validate(&command);
        if validated != GdiStatus::Validated {
            self.reject(validated);
            return;
        }

        let input_pixels = matches!(
            packet.opcode,
            LIGHTNING_GDI_UPLOAD | LIGHTNING_GDI_BLEND_UPLOAD | LIGHTNING_GDI_RASTER
        ) || (packet.opcode == LIGHTNING_GDI_ROP3
            && packet.flags == LIGHTNING_GDI_ROP_SOURCE_UPLOAD);
        let pixel_bytes = if input_pixels {
            packet.pixel_bytes
        } else {
            0
        };
        if pixel_bytes > LIGHTNING_GDI_MAX_PENDING_PIXEL_BYTES - self.retained_bytes {
            self.reject(GdiStatus::Busy);
            return;
        }

        let mut pixels = Vec::new();
        if pixel_bytes != 0 {
            let len = pixel_bytes as usize;
            if pixels.try_reserve_exact(len).is_err() {
                self.reject(GdiStatus::NoMemory);
                return;
            }
            pixels.extend_from_slice(
                &transfer[LIGHTNING_GDI_PIXEL_OFFSET..LIGHTNING_GDI_PIXEL_OFFSET + len],
            );
        }

        let owner_ticket = ((packet.epoch as u64) << 32) | packet.sequence as u64;
        if candidate.accepted(&command, owner_ticket) != GdiStatus::Validated
            || !self.window.reserve(
                candidate.mode(),
                packet.sequence,
                packet.opcode == LIGHTNING_GDI_READBACK,
            )
            || !self.window.accepted(candidate.mode(), packet.sequence)
        {
            self.lost();
            return;
        }

        let slot = (self.head + self.count) % LIGHTNING_GDI_MAX_PENDING_FENCES;
        self.commands[slot] = QueuedCommand {
            command,
            pixels,
            retained_bytes: pixel_bytes,
            owner_ticket,
            gpu_ticket: 0,
            submitted: false,
            superseded: false,
        };
        self.retained_bytes += pixel_bytes;
        self.count += 1;
        self.state = candidate;
        self.retired = false;
        self.status = LIGHTNING_GDI_ACCEPTED;
        self.result = LIGHTNING_GDI_OK;

        if packet.opcode == LIGHTNING_GDI_BIND {
            if !self.damage.configure(actual_width, actual_height) {
                self.lost();
                return;
            }
            self.published = LightningGdiFrame::default();
            self.snapshot = LightningGdiFrame::default();
            self.snapshot_in_flight = false;
        }
        if is_replaceable(&packet) {
            self.replaceable_presents += 1;
            self.supersede();
        }
    }

    fn issue<G: GdiGpuOps>(entry: &mut QueuedCommand, gpu: &mut G) -> (LightningGdiGpuResult, u64) {
        let header = entry.command.header;
        let clips = &entry.command.clips[..header.clip_count as usize];
        if !gpu.select(target_surface(header.surfaces), source_surface(header.surfaces)) {
            return (LightningGdiGpuResult::Invalid, 0);
        }
        match header.opcode {
            LIGHTNING_GDI_SURFACE_CREATE => gpu.surface_create(
                target_surface(header.surfaces),
                header.destination.width,
                header.destination.height,
            ),
            LIGHTNING_GDI_SURFACE_DESTROY => gpu.surface_destroy(target_surface(header.surfaces)),
            LIGHTNING_GDI_BIND => {
                let reset = gpu.reset();
                if reset != LightningGdiGpuResult::Ready {
                    return (reset, 0);
                }
                gpu.initialize(header.destination.width, header.destination.height)
            }
            LIGHTNING_GDI_FILL => gpu.fill(header.destination, clips, header.color),
            LIGHTNING_GDI_COPY => gpu.copy(header.destination, header.source_x, header.source_y, clips),
            LIGHTNING_GDI_UPLOAD => gpu.upload(header.destination, clips, &entry.pixels),
            LIGHTNING_GDI_BLEND_UPLOAD => gpu.blend(
                header.destination,
                clips,
                &entry.pixels,
                header.constant_alpha,
                header.flags,
            ),
            LIGHTNING_GDI_ROP3 => gpu.rop3(
                header.destination,
                clips,
                header.source_x,
                header.source_y,
                &entry.pixels,
                header.flags,
                header.color,
                header.constant_alpha,
            ),
            LIGHTNING_GDI_RASTER => {
                gpu.raster(header.destination, clips, &entry.command.raster, &entry.pixels)
            }
            LIGHTNING_GDI_GRADIENT => {
                gpu.gradient(header.destination, clips, &entry.command.gradient)
            }
            LIGHTNING_GDI_EXTERNAL_IMAGE => {
                let (copied, ticket) = gpu.external_image(
                    header.destination,
                    header.source_x,
                    header.source_y,
                    clips,
                    &entry.command.external,
                );
                if copied == LightningGdiGpuResult::SourceGone {
                    gpu.checkpoint()
                } else {
                    (copied, ticket)
                }
            }
            LIGHTNING_GDI_READBACK => gpu.readback_begin(header.destination),
            LIGHTNING_GDI_FENCE | LIGHTNING_GDI_BEGIN_GROUP | LIGHTNING_GDI_END_GROUP => {
                gpu.checkpoint()
            }
            _ => (LightningGdiGpuResult::Invalid, 0),
        }
    }

    fn issue_fills<G: GdiGpuOps>(
        &self,
        first: usize,
        budget: u32,
        gpu: &mut G,
    ) -> (LightningGdiGpuResult, usize, u64) {
        let mut batch = FillBatch::default();
        if !batch.configure(self.state.mode()) {
            return (LightningGdiGpuResult::Invalid, 0, 0);
        }
        let mut grouped = 0usize;
        for index in first..self.count {
            if grouped as u32 >= budget {
                break;
            }
            let entry = &self.commands[(self.head + index) % LIGHTNING_GDI_MAX_PENDING_FENCES];
            if entry.submitted || !batch.append(&entry.command) {
                break;
            }
            grouped += 1;
        }
        if grouped == 0 || !gpu.select(0, 0) {
            return (LightningGdiGpuResult::Invalid, 0, 0);
        }
        let (res, ticket) = gpu.fill(batch.destination(), batch.clips(), batch.color());
        (res, grouped, ticket)
    }

    pub fn set_available(&mut self, available: bool) {
        if !available && !self.retired {
            self.lost();
        } else {
            self.available = available && !self.state.poisoned() && !self.reset_requested;
        }
    }

    pub fn set_external_available(&mut self, available: bool) {
        self.external_available = available;
    }

    pub fn set_mailbox(&mut self, enabled: bool) {
        self.mailbox = enabled;
    }

    pub fn held(&self) -> u32 {
        if self.count == 0 || self.reset_requested || self.state.poisoned() {
            return 0;
        }
        let latest = &self.commands[(self.head + self.count - 1) % LIGHTNING_GDI_MAX_PENDING_FENCES];
        if !latest.submitted && is_replaceable(&latest.command.header) {
            latest.command.header.sequence
        } else {
            0
        }
    }

    pub fn needs_work(&self) -> bool {
        self.reset_requested || (!self.state.poisoned() && self.count != 0)
    }

    pub fn needs_work_beyond_hold(&self) -> bool {
        self.needs_work() && !(self.count == 1 && self.held() != 0)
    }

    pub fn present_counts(&self) -> (u64, u64) {
        (self.replaceable_presents, self.superseded_presents)
    }

    pub fn can_free(&self) -> bool {
        self.retired && self.count == 0 && !self.reset_requested
    }

    pub fn read(&self, address: u32) -> Option<u32> {
        let mode = self.state.mode();
        Some(match address {
            LIGHTNING_GDI_REG_MAGIC => LIGHTNING_GDI_MAGIC,
            LIGHTNING_GDI_REG_VERSION => LIGHTNING_GDI_VERSION,
            LIGHTNING_GDI_REG_CAPABILITIES => {
                if self.available && !self.state.poisoned() && !self.reset_requested {
                    LIGHTNING_GDI_CAPABILITIES
                        | if self.external_available {
                            LIGHTNING_GDI_CAP_EXTERNAL_IMAGE
                        } else {
                            0
                        }
                        | if self.external_available && self.mailbox {
                            LIGHTNING_GDI_CAP_EXTERNAL_MAILBOX
                        } else {
                            0
                        }
                } else {
                    0
                }
            }
            LIGHTNING_GDI_REG_COMMAND => 0,
            LIGHTNING_GDI_REG_STATUS => {
                if self.state.poisoned() {
                    LIGHTNING_GDI_LOST
                } else {
                    self.status
                }
            }
            LIGHTNING_GDI_REG_RESULT => self.result,
            LIGHTNING_GDI_REG_ACCEPTED_SEQUENCE => self.state.accepted_sequence(),
            LIGHTNING_GDI_REG_COMPLETED_SEQUENCE => self.state.completed_sequence(),
            LIGHTNING_GDI_REG_EPOCH => mode.epoch,
            LIGHTNING_GDI_REG_MODE_GENERATION => mode.generation,
            LIGHTNING_GDI_REG_CANVAS_REVISION => self.state.canvas_revision(),
            LIGHTNING_GDI_REG_WIDTH => mode.width,
            LIGHTNING_GDI_REG_HEIGHT => mode.height,
            LIGHTNING_GDI_REG_MAX_PIXEL_BYTES => LIGHTNING_GDI_MAX_PIXEL_BYTES,
            LIGHTNING_GDI_REG_READBACK_SEQUENCE => self.readback_sequence,
            LIGHTNING_GDI_REG_TRANSFER_BYTES => LIGHTNING_GDI_TRANSFER_BYTES as u32,
            LIGHTNING_GDI_REG_PUBLISHED_SEQUENCE => self.published.revision,
            LIGHTNING_GDI_REG_PUBLISHED_EPOCH => self.published.epoch,
            LIGHTNING_GDI_REG_PUBLISHED_MODE_GENERATION => self.published.mode_generation,
            LIGHTNING_GDI_REG_RESET_GENERATION => self.reset_generation,
            LIGHTNING_GDI_REG_FLAGS => {
                (if self.state.publication_ready() {
                    LIGHTNING_GDI_FLAG_READY
                } else {
                    0
                }) | (if self.reset_requested {
                    LIGHTNING_GDI_FLAG_RESETTING
                } else {
                    0
                }) | (if self.state.poisoned() {
                    LIGHTNING_GDI_FLAG_POISONED
                } else {
                    0
                }) | (if self.retired {
                    LIGHTNING_GDI_FLAG_RETIRED
                } else {
                    0
                })
            }
            _ => return None,
        })
    }

    pub fn write(
        &mut self,
        address: u32,
        value: u32,
        bar4: Option<&[u8]>,
        actual_width: u32,
        actual_height: u32,
    ) -> bool {
        if address != LIGHTNING_GDI_REG_COMMAND {
            return false;
        }
        if value == LIGHTNING_GDI_SUBMIT {
            self.submit(bar4, actual_width, actual_height);
        } else if value == LIGHTNING_GDI_RESET {
            self.request_reset();
        } else {
            self.reject(GdiStatus::BadPacket);
        }
        true
    }

    pub fn pump_holding<G: GdiGpuOps>(
        &mut self,
        gpu: &mut G,
        mut bar4: Option<&mut [u8]>,
        hold_latest: bool,
    ) {
        if self.reset_requested {
            let reset = gpu.reset();
            if reset == LightningGdiGpuResult::Ready {
                self.clear_retired();
            } else if !matches!(
                reset,
                LightningGdiGpuResult::Busy | LightningGdiGpuResult::Pending
            ) {
                self.lost();
            }
            return;
        }
        if self.state.poisoned() {
            return;
        }

        let mut index = 0usize;
        let mut issued = 0u32;
        while index < self.count && issued < PUMP_BUDGET {
            let slot = (self.head + index) % LIGHTNING_GDI_MAX_PENDING_FENCES;
            if self.commands[slot].submitted {
                index += 1;
                continue;
            }
            if hold_latest
                && index + 1 == self.count
                && is_replaceable(&self.commands[slot].command.header)
            {
                break;
            }
            let header = self.commands[slot].command.header;
            let fill = header.opcode == LIGHTNING_GDI_FILL && header.surfaces == 0;
            let (submitted, grouped, ticket) = if fill {
                self.issue_fills(index, PUMP_BUDGET - issued, gpu)
            } else {
                let (res, tick) = Self::issue(&mut self.commands[slot], gpu);
                (res, 1, tick)
            };
            if submitted == LightningGdiGpuResult::Busy {
                break;
            }
            if submitted != LightningGdiGpuResult::Pending || ticket == 0 {
                self.lost();
                return;
            }
            for offset in 0..grouped {
                let gslot = (self.head + index + offset) % LIGHTNING_GDI_MAX_PENDING_FENCES;
                let entry = &mut self.commands[gslot];
                entry.gpu_ticket = ticket;
                entry.submitted = true;
                self.retained_bytes -= entry.retained_bytes;
                entry.retained_bytes = 0;
                entry.pixels.clear();
                entry.pixels.shrink_to_fit();
            }
            issued += grouped as u32;
            index += grouped;
        }

        for _ in 0..PUMP_BUDGET {
            if self.count == 0 {
                break;
            }
            if self.retire_front(Some(gpu), bar4.as_deref_mut()) != Retirement::Retired {
                break;
            }
        }
    }

    pub fn frame(&self) -> Option<LightningGdiFrame> {
        if !self.available
            || self.reset_requested
            || self.snapshot_in_flight
            || !self.state.publication_ready()
            || self.state.canvas_revision() == self.published.revision
            || self.damage.is_empty()
        {
            return None;
        }
        let mode = self.state.mode();
        let mut frame = LightningGdiFrame {
            mode_generation: mode.generation,
            epoch: mode.epoch,
            revision: self.state.canvas_revision(),
            width: mode.width,
            height: mode.height,
            ..LightningGdiFrame::default()
        };
        self.damage.export_frame(&mut frame);
        Some(frame)
    }

    pub fn snapshot(&mut self, frame: &LightningGdiFrame) -> bool {
        let Some(current) = self.frame() else {
            return false;
        };
        if !same_frame(&current, frame) {
            return false;
        }
        self.snapshot = *frame;
        self.snapshot_in_flight = true;
        self.damage.clear();
        true
    }

    pub fn snapshot_current(&self, frame: &LightningGdiFrame) -> bool {
        if !self.snapshot_in_flight
            || self.reset_requested
            || self.state.poisoned()
            || !same_frame(&self.snapshot, frame)
        {
            return false;
        }
        let mode = self.state.mode();
        frame.mode_generation == mode.generation
            && frame.epoch == mode.epoch
            && frame.width == mode.width
            && frame.height == mode.height
            && frame.revision <= self.state.completed_sequence()
    }

    pub fn published(&mut self, frame: &LightningGdiFrame, success: bool) -> bool {
        if !self.snapshot_current(frame) {
            return false;
        }
        if !success {
            self.lost();
            return false;
        }
        self.published = *frame;
        self.snapshot = LightningGdiFrame::default();
        self.snapshot_in_flight = false;
        true
    }

    pub fn request_reset(&mut self) {
        self.reset_requested = true;
        self.retired = false;
        self.state.poison();
        self.window.uncertain();
    }

    pub fn reset_complete(&self) -> bool {
        self.retired && !self.reset_requested && self.count == 0
    }

    pub fn retire_after_context_destroy(&mut self) {
        self.available = false;
        self.clear_retired();
    }
}

struct NoopGpu;
impl GdiGpuOps for NoopGpu {
    fn set_external_lookup(&mut self, _: LightningGdiExternalLookup, _: *mut c_void) {}
    fn initialize(&mut self, _: u32, _: u32) -> (LightningGdiGpuResult, u64) {
        (LightningGdiGpuResult::Unavailable, 0)
    }
    fn select(&mut self, _: u32, _: u32) -> bool {
        false
    }
    fn surface_create(&mut self, _: u32, _: u32, _: u32) -> (LightningGdiGpuResult, u64) {
        (LightningGdiGpuResult::Unavailable, 0)
    }
    fn surface_destroy(&mut self, _: u32) -> (LightningGdiGpuResult, u64) {
        (LightningGdiGpuResult::Unavailable, 0)
    }
    fn fill(
        &mut self,
        _: LightningDisplayRect,
        _: &[LightningDisplayRect],
        _: u32,
    ) -> (LightningGdiGpuResult, u64) {
        (LightningGdiGpuResult::Unavailable, 0)
    }
    fn copy(
        &mut self,
        _: LightningDisplayRect,
        _: u32,
        _: u32,
        _: &[LightningDisplayRect],
    ) -> (LightningGdiGpuResult, u64) {
        (LightningGdiGpuResult::Unavailable, 0)
    }
    fn external_image(
        &mut self,
        _: LightningDisplayRect,
        _: u32,
        _: u32,
        _: &[LightningDisplayRect],
        _: &LightningGdiExternalImage,
    ) -> (LightningGdiGpuResult, u64) {
        (LightningGdiGpuResult::Unavailable, 0)
    }
    fn upload(
        &mut self,
        _: LightningDisplayRect,
        _: &[LightningDisplayRect],
        _: &[u8],
    ) -> (LightningGdiGpuResult, u64) {
        (LightningGdiGpuResult::Unavailable, 0)
    }
    fn blend(
        &mut self,
        _: LightningDisplayRect,
        _: &[LightningDisplayRect],
        _: &[u8],
        _: u32,
        _: u32,
    ) -> (LightningGdiGpuResult, u64) {
        (LightningGdiGpuResult::Unavailable, 0)
    }
    fn rop3(
        &mut self,
        _: LightningDisplayRect,
        _: &[LightningDisplayRect],
        _: u32,
        _: u32,
        _: &[u8],
        _: u32,
        _: u32,
        _: u32,
    ) -> (LightningGdiGpuResult, u64) {
        (LightningGdiGpuResult::Unavailable, 0)
    }
    fn raster(
        &mut self,
        _: LightningDisplayRect,
        _: &[LightningDisplayRect],
        _: &LightningGdiRasterOperands,
        _: &[u8],
    ) -> (LightningGdiGpuResult, u64) {
        (LightningGdiGpuResult::Unavailable, 0)
    }
    fn gradient(
        &mut self,
        _: LightningDisplayRect,
        _: &[LightningDisplayRect],
        _: &LightningGdiGradientOperands,
    ) -> (LightningGdiGpuResult, u64) {
        (LightningGdiGpuResult::Unavailable, 0)
    }
    fn readback_begin(&mut self, _: LightningDisplayRect) -> (LightningGdiGpuResult, u64) {
        (LightningGdiGpuResult::Unavailable, 0)
    }
    fn readback_copy(&mut self, _: u64, _: &mut [u8]) -> LightningGdiGpuResult {
        LightningGdiGpuResult::Unavailable
    }
    fn checkpoint(&mut self) -> (LightningGdiGpuResult, u64) {
        (LightningGdiGpuResult::Unavailable, 0)
    }
    fn poll(&mut self, _: u64) -> LightningGdiGpuResult {
        LightningGdiGpuResult::Unavailable
    }
    fn reset(&mut self) -> LightningGdiGpuResult {
        LightningGdiGpuResult::Unavailable
    }
    fn diagnostics(&self) -> LightningGdiGpuDiagnostics {
        LightningGdiGpuDiagnostics::default()
    }
}

// ── C ABI exports (`include/hw/lightning/lightning-gdi-controller.h`) ───────

#[unsafe(no_mangle)]
pub extern "C" fn lightning_gdi_controller_new() -> *mut LightningGdiController {
    Box::into_raw(Box::new(LightningGdiController::new()))
}

/// # Safety
/// `controller` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_controller_set_available(
    controller: *mut LightningGdiController,
    available: bool,
) {
    if let Some(c) = unsafe { controller.as_mut() } {
        c.set_available(available);
    }
}

/// # Safety
/// `controller` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_controller_set_external_available(
    controller: *mut LightningGdiController,
    available: bool,
) {
    if let Some(c) = unsafe { controller.as_mut() } {
        c.set_external_available(available);
    }
}

/// # Safety
/// `controller` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_controller_set_mailbox(
    controller: *mut LightningGdiController,
    enabled: bool,
) {
    if let Some(c) = unsafe { controller.as_mut() } {
        c.set_mailbox(enabled);
    }
}

/// # Safety
/// `controller` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_controller_held(
    controller: *const LightningGdiController,
) -> u32 {
    unsafe { controller.as_ref() }.map_or(0, |c| c.held())
}

/// # Safety
/// `controller` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_controller_needs_work(
    controller: *const LightningGdiController,
) -> bool {
    unsafe { controller.as_ref() }.is_some_and(|c| c.needs_work())
}

/// # Safety
/// `controller` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_controller_needs_work_beyond_hold(
    controller: *const LightningGdiController,
) -> bool {
    unsafe { controller.as_ref() }.is_some_and(|c| c.needs_work_beyond_hold())
}

/// # Safety
/// Pointer arguments must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_controller_present_counts(
    controller: *const LightningGdiController,
    accepted: *mut u64,
    dropped: *mut u64,
) {
    let (a, d) = unsafe { controller.as_ref() }.map_or((0, 0), |c| c.present_counts());
    if let Some(out) = unsafe { accepted.as_mut() } {
        *out = a;
    }
    if let Some(out) = unsafe { dropped.as_mut() } {
        *out = d;
    }
}

/// # Safety
/// `controller` must be null or returned by `lightning_gdi_controller_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_controller_free(
    controller: *mut LightningGdiController,
) -> bool {
    let Some(c) = (unsafe { controller.as_ref() }) else {
        return true;
    };
    if !c.can_free() {
        return false;
    }
    unsafe { drop(Box::from_raw(controller)) };
    true
}

/// # Safety
/// Pointer arguments must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_controller_read(
    controller: *const LightningGdiController,
    address: u32,
    value: *mut u32,
) -> bool {
    let (Some(c), Some(out)) = (unsafe { controller.as_ref() }, unsafe { value.as_mut() }) else {
        return false;
    };
    let Some(v) = c.read(address) else {
        return false;
    };
    *out = v;
    true
}

/// # Safety
/// `bar4`, when non-null, must be readable for `bar4_bytes`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_controller_write(
    controller: *mut LightningGdiController,
    address: u32,
    value: u32,
    bar4: *const u8,
    bar4_bytes: usize,
    actual_width: u32,
    actual_height: u32,
) -> bool {
    let Some(c) = (unsafe { controller.as_mut() }) else {
        return false;
    };
    let slice = if bar4.is_null() {
        None
    } else {
        Some(unsafe { core::slice::from_raw_parts(bar4, bar4_bytes) })
    };
    c.write(address, value, slice, actual_width, actual_height)
}

#[cfg(feature = "opengl")]
/// # Safety
/// `controller` and `gpu` must be valid; `bar4` must be writable for `bar4_bytes` when non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_controller_pump(
    controller: *mut LightningGdiController,
    gpu: *mut crate::gdi_gpu::LightningGdiGpu,
    bar4: *mut u8,
    bar4_bytes: usize,
) {
    unsafe { lightning_gdi_controller_pump_holding(controller, gpu, bar4, bar4_bytes, false) };
}

#[cfg(feature = "opengl")]
/// # Safety
/// `controller` and `gpu` must be valid; `bar4` must be writable for `bar4_bytes` when non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_controller_pump_holding(
    controller: *mut LightningGdiController,
    gpu: *mut crate::gdi_gpu::LightningGdiGpu,
    bar4: *mut u8,
    bar4_bytes: usize,
    hold_latest: bool,
) {
    let (Some(c), Some(g)) = (unsafe { controller.as_mut() }, unsafe { gpu.as_mut() }) else {
        return;
    };
    let slice = if bar4.is_null() {
        None
    } else {
        Some(unsafe { core::slice::from_raw_parts_mut(bar4, bar4_bytes) })
    };
    c.pump_holding(g, slice, hold_latest);
}

/// # Safety
/// Pointer arguments must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_controller_frame(
    controller: *const LightningGdiController,
    frame: *mut LightningGdiFrame,
) -> bool {
    let (Some(c), Some(out)) = (unsafe { controller.as_ref() }, unsafe { frame.as_mut() }) else {
        return false;
    };
    let Some(f) = c.frame() else {
        return false;
    };
    *out = f;
    true
}

/// # Safety
/// Pointer arguments must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_controller_snapshot(
    controller: *mut LightningGdiController,
    frame: *const LightningGdiFrame,
) -> bool {
    let (Some(c), Some(f)) = (unsafe { controller.as_mut() }, unsafe { frame.as_ref() }) else {
        return false;
    };
    c.snapshot(f)
}

/// # Safety
/// Pointer arguments must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_controller_snapshot_current(
    controller: *const LightningGdiController,
    frame: *const LightningGdiFrame,
) -> bool {
    let (Some(c), Some(f)) = (unsafe { controller.as_ref() }, unsafe { frame.as_ref() }) else {
        return false;
    };
    c.snapshot_current(f)
}

/// # Safety
/// Pointer arguments must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_controller_published(
    controller: *mut LightningGdiController,
    frame: *const LightningGdiFrame,
    success: bool,
) -> bool {
    let (Some(c), Some(f)) = (unsafe { controller.as_mut() }, unsafe { frame.as_ref() }) else {
        return false;
    };
    c.published(f, success)
}

/// # Safety
/// `controller` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_controller_request_reset(
    controller: *mut LightningGdiController,
) {
    if let Some(c) = unsafe { controller.as_mut() } {
        c.request_reset();
    }
}

/// # Safety
/// `controller` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_controller_reset_complete(
    controller: *const LightningGdiController,
) -> bool {
    unsafe { controller.as_ref() }.is_some_and(|c| c.reset_complete())
}

/// # Safety
/// `controller` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_controller_retire_after_context_destroy(
    controller: *mut LightningGdiController,
) {
    if let Some(c) = unsafe { controller.as_mut() } {
        c.retire_after_context_destroy();
    }
}
