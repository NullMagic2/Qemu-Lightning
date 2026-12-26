//! Module: lightning.display.gdi_publication
//! Purpose: Three-slot immutable GPU publication pool with explicit GLsync consumer retirement.
//! Created: 2026-12-25

use crate::gdi_damage::{PUBLICATION_SLOTS, PublicationHistory};
use crate::gdi_gpu::LightningGdiGpu;
use crate::gdi_runtime::GdiPublicationOps;
use crate::gl::{
    self, EGL_NO_CONTEXT, EGLContext, GL_ALREADY_SIGNALED, GL_BGRA, GL_COLOR_ATTACHMENT0,
    GL_CONDITION_SATISFIED, GL_DRAW_FRAMEBUFFER, GL_DRAW_FRAMEBUFFER_BINDING, GL_FRAMEBUFFER,
    GL_FRAMEBUFFER_COMPLETE, GL_NEAREST, GL_NO_ERROR, GL_PIXEL_UNPACK_BUFFER,
    GL_PIXEL_UNPACK_BUFFER_BINDING, GL_READ_FRAMEBUFFER, GL_READ_FRAMEBUFFER_BINDING, GL_RGBA8,
    GL_SYNC_GPU_COMMANDS_COMPLETE, GL_TEXTURE_2D, GL_TEXTURE_BINDING_2D, GL_TEXTURE_MAG_FILTER,
    GL_TEXTURE_MIN_FILTER, GL_UNSIGNED_BYTE, GL_WAIT_FAILED, GLint, GLsizei, GLsync, GLuint,
};
use crate::types::{
    LIGHTNING_GDI_MAX_DIMENSION, LIGHTNING_GDI_PIXEL_BYTES, LIGHTNING_GDI_PUBLICATION_CONSUMERS,
    LightningGdiFrame, LightningGdiGpuDiagnostics, LightningGdiGpuImage, LightningGdiGpuResult,
};
use core::ffi::c_void;

#[derive(Clone, Copy, Eq, PartialEq)]
enum SlotState {
    Free,
    Copying,
    Ready,
    Current,
    Retired,
    Quarantined,
}

#[derive(Clone, Copy)]
struct Slot {
    texture: GLuint,
    framebuffer: GLuint,
    copy: GLsync,
    consumers: [GLsync; LIGHTNING_GDI_PUBLICATION_CONSUMERS],
    consumer_count: usize,
    frame: LightningGdiFrame,
    state: SlotState,
    cancelled: bool,
    full_copy: bool,
    copied_pixels: u64,
    damage_pixels: u64,
}

impl Default for Slot {
    fn default() -> Self {
        Self {
            texture: 0,
            framebuffer: 0,
            copy: core::ptr::null_mut(),
            consumers: [core::ptr::null_mut(); LIGHTNING_GDI_PUBLICATION_CONSUMERS],
            consumer_count: 0,
            frame: LightningGdiFrame::default(),
            state: SlotState::Free,
            cancelled: false,
            full_copy: false,
            copied_pixels: 0,
            damage_pixels: 0,
        }
    }
}

unsafe fn signaled(fence: GLsync) -> (bool, bool) {
    let result = unsafe { gl::epoxy_glClientWaitSync(fence, 0, 0) };
    (
        result == GL_ALREADY_SIGNALED || result == GL_CONDITION_SATISFIED,
        result == GL_WAIT_FAILED,
    )
}

unsafe fn delete_slot(slot: &mut Slot) {
    unsafe {
        if !slot.copy.is_null() {
            gl::epoxy_glDeleteSync(slot.copy);
        }
        for &c in &slot.consumers[..slot.consumer_count] {
            if !c.is_null() {
                gl::epoxy_glDeleteSync(c);
            }
        }
        if slot.framebuffer != 0 {
            gl::epoxy_glDeleteFramebuffers(1, &slot.framebuffer);
        }
        if slot.texture != 0 {
            gl::epoxy_glDeleteTextures(1, &slot.texture);
        }
    }
    *slot = Slot::default();
}

struct Bindings {
    draw: GLint,
    read: GLint,
    texture: GLint,
    unpack: GLint,
}

impl Bindings {
    unsafe fn new() -> Self {
        let mut b = Self {
            draw: 0,
            read: 0,
            texture: 0,
            unpack: 0,
        };
        unsafe {
            gl::epoxy_glGetIntegerv(GL_DRAW_FRAMEBUFFER_BINDING, &mut b.draw);
            gl::epoxy_glGetIntegerv(GL_READ_FRAMEBUFFER_BINDING, &mut b.read);
            gl::epoxy_glGetIntegerv(GL_TEXTURE_BINDING_2D, &mut b.texture);
            gl::epoxy_glGetIntegerv(GL_PIXEL_UNPACK_BUFFER_BINDING, &mut b.unpack);
            gl::epoxy_glBindBuffer(GL_PIXEL_UNPACK_BUFFER, 0);
        }
        b
    }
}

impl Drop for Bindings {
    fn drop(&mut self) {
        unsafe {
            gl::epoxy_glBindFramebuffer(GL_DRAW_FRAMEBUFFER, self.draw as GLuint);
            gl::epoxy_glBindFramebuffer(GL_READ_FRAMEBUFFER, self.read as GLuint);
            gl::epoxy_glBindTexture(GL_TEXTURE_2D, self.texture as GLuint);
            gl::epoxy_glBindBuffer(GL_PIXEL_UNPACK_BUFFER, self.unpack as GLuint);
        }
    }
}

pub struct LightningGdiPublication {
    slots: [Slot; PUBLICATION_SLOTS],
    context: EGLContext,
    share_fence: GLsync,
    pending: Option<usize>,
    current: Option<usize>,
    lost: bool,
    detached: bool,
    error_stage: u32,
    gl_error: u32,
    history: PublicationHistory,
    next_slot: usize,
    copied_pixels: u64,
    copied_bytes: u64,
    full_snapshots: u64,
    partial_snapshots: u64,
    damage_pixels: u64,
}

impl Default for LightningGdiPublication {
    fn default() -> Self {
        Self::new()
    }
}

impl LightningGdiPublication {
    pub fn new() -> Self {
        Self {
            slots: [Slot::default(); PUBLICATION_SLOTS],
            context: EGL_NO_CONTEXT,
            share_fence: core::ptr::null_mut(),
            pending: None,
            current: None,
            lost: false,
            detached: true,
            error_stage: 0,
            gl_error: 0,
            history: PublicationHistory::new(),
            next_slot: 0,
            copied_pixels: 0,
            copied_bytes: 0,
            full_snapshots: 0,
            partial_snapshots: 0,
            damage_pixels: 0,
        }
    }

    fn is_current(&self) -> bool {
        self.context != EGL_NO_CONTEXT
            && unsafe { gl::epoxy_eglGetCurrentContext() } == self.context
    }

    fn retire(&mut self, fences: &[*mut c_void], mut success: bool) -> bool {
        if fences.len() > LIGHTNING_GDI_PUBLICATION_CONSUMERS {
            self.lost = true;
            return false;
        }
        if let Some(cur) = self.current {
            let old = &mut self.slots[cur];
            old.state = if success {
                SlotState::Retired
            } else {
                SlotState::Quarantined
            };
            old.consumer_count = fences.len();
            for (i, &fence) in fences.iter().enumerate() {
                old.consumers[i] = fence;
                if fence.is_null() {
                    success = false;
                }
            }
            if fences.is_empty() {
                success = false;
            }
        } else {
            for &fence in fences {
                if !fence.is_null() {
                    unsafe { gl::epoxy_glDeleteSync(fence) };
                }
            }
        }
        self.current = None;
        self.lost |= !success;
        success
    }

    pub fn pending(&self) -> bool {
        self.slots.iter().any(|s| {
            matches!(
                s.state,
                SlotState::Copying | SlotState::Ready | SlotState::Retired
            )
        })
    }

    pub fn idle(&self) -> bool {
        !self.lost && self.current.is_none() && !self.pending()
    }

    fn destroy_gl_objects(&mut self) {
        for slot in &mut self.slots {
            unsafe { delete_slot(slot) };
        }
        if !self.share_fence.is_null() {
            unsafe { gl::epoxy_glDeleteSync(self.share_fence) };
            self.share_fence = core::ptr::null_mut();
        }
    }
}

impl GdiPublicationOps<LightningGdiGpu> for LightningGdiPublication {
    fn prepare(&mut self) -> LightningGdiGpuResult {
        if self.context == EGL_NO_CONTEXT {
            self.context = unsafe { gl::epoxy_eglGetCurrentContext() };
        }
        if !self.is_current() {
            return LightningGdiGpuResult::Unavailable;
        }
        if self.lost {
            return LightningGdiGpuResult::Lost;
        }
        if self.share_fence.is_null() {
            unsafe {
                self.share_fence = gl::epoxy_glFenceSync(GL_SYNC_GPU_COMMANDS_COMPLETE, 0);
                gl::epoxy_glFlush();
            }
            if self.share_fence.is_null() {
                self.error_stage = 3;
                self.gl_error = unsafe { gl::epoxy_glGetError() };
                self.lost = true;
                return LightningGdiGpuResult::Lost;
            }
        }
        LightningGdiGpuResult::Ready
    }

    fn poll(&mut self) -> LightningGdiGpuResult {
        if self.context == EGL_NO_CONTEXT {
            return LightningGdiGpuResult::Ready;
        }
        if !self.is_current() {
            return LightningGdiGpuResult::Unavailable;
        }
        if self.lost {
            return LightningGdiGpuResult::Lost;
        }
        for index in 0..PUBLICATION_SLOTS {
            match self.slots[index].state {
                SlotState::Copying => {
                    let (done, failed) = unsafe { signaled(self.slots[index].copy) };
                    if done {
                        if !self.history.complete(index) {
                            self.lost = true;
                            return LightningGdiGpuResult::Lost;
                        }
                        let slot = &mut self.slots[index];
                        self.copied_pixels =
                            self.copied_pixels.saturating_add(slot.copied_pixels);
                        self.copied_bytes = self
                            .copied_bytes
                            .saturating_add(slot.copied_pixels * LIGHTNING_GDI_PIXEL_BYTES as u64);
                        self.damage_pixels =
                            self.damage_pixels.saturating_add(slot.damage_pixels);
                        if slot.full_copy {
                            self.full_snapshots = self.full_snapshots.saturating_add(1);
                        } else {
                            self.partial_snapshots = self.partial_snapshots.saturating_add(1);
                        }
                        unsafe { gl::epoxy_glDeleteSync(slot.copy) };
                        slot.copy = core::ptr::null_mut();
                        slot.state = if slot.cancelled {
                            self.pending = None;
                            SlotState::Free
                        } else {
                            SlotState::Ready
                        };
                    } else if failed {
                        self.error_stage = 4;
                        self.gl_error = unsafe { gl::epoxy_glGetError() };
                        self.lost = true;
                        return LightningGdiGpuResult::Lost;
                    }
                }
                SlotState::Retired => {
                    let mut done = true;
                    let slot = &mut self.slots[index];
                    for c in &mut slot.consumers[..slot.consumer_count] {
                        if c.is_null() {
                            continue;
                        }
                        let (sig, failed) = unsafe { signaled(*c) };
                        if sig {
                            unsafe { gl::epoxy_glDeleteSync(*c) };
                            *c = core::ptr::null_mut();
                        } else {
                            done = false;
                        }
                        if failed {
                            self.error_stage = 4;
                            self.gl_error = unsafe { gl::epoxy_glGetError() };
                            self.lost = true;
                            return LightningGdiGpuResult::Lost;
                        }
                    }
                    if done {
                        slot.consumer_count = 0;
                        slot.state = SlotState::Free;
                    }
                }
                _ => {}
            }
        }
        LightningGdiGpuResult::Ready
    }

    fn begin(
        &mut self,
        gpu: &mut LightningGdiGpu,
        frame: &LightningGdiFrame,
    ) -> LightningGdiGpuResult {
        if frame.width == 0
            || frame.height == 0
            || frame.width > LIGHTNING_GDI_MAX_DIMENSION
            || frame.height > LIGHTNING_GDI_MAX_DIMENSION
        {
            return LightningGdiGpuResult::Invalid;
        }
        let prepared = self.prepare();
        if prepared != LightningGdiGpuResult::Ready {
            return prepared;
        }
        let polled = self.poll();
        if polled != LightningGdiGpuResult::Ready {
            return polled;
        }
        if self.pending.is_some() {
            return LightningGdiGpuResult::Busy;
        }

        let mut free = [false; PUBLICATION_SLOTS];
        let mut any_free = false;
        for (index, slot) in self.slots.iter().enumerate() {
            free[index] = slot.state == SlotState::Free;
            any_free |= free[index];
            if free[index]
                && (slot.frame.width != frame.width
                    || slot.frame.height != frame.height
                    || slot.texture == 0)
            {
                self.history.invalidate_slot(index);
            }
        }
        if !any_free {
            return LightningGdiGpuResult::Busy;
        }
        let Some((plan, index)) = self.history.choose(free, self.next_slot, frame) else {
            return LightningGdiGpuResult::Invalid;
        };

        let _bindings = unsafe { Bindings::new() };
        let slot = &mut self.slots[index];
        if slot.frame.width != frame.width || slot.frame.height != frame.height || slot.texture == 0
        {
            unsafe {
                delete_slot(slot);
                gl::epoxy_glGenTextures(1, &mut slot.texture);
                gl::epoxy_glBindTexture(GL_TEXTURE_2D, slot.texture);
                gl::epoxy_glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
                gl::epoxy_glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
                gl::epoxy_glTexImage2D(
                    GL_TEXTURE_2D,
                    0,
                    GL_RGBA8,
                    frame.width as GLsizei,
                    frame.height as GLsizei,
                    0,
                    GL_BGRA,
                    GL_UNSIGNED_BYTE,
                    core::ptr::null(),
                );
                gl::epoxy_glGenFramebuffers(1, &mut slot.framebuffer);
                gl::epoxy_glBindFramebuffer(GL_FRAMEBUFFER, slot.framebuffer);
                gl::epoxy_glFramebufferTexture2D(
                    GL_FRAMEBUFFER,
                    GL_COLOR_ATTACHMENT0,
                    GL_TEXTURE_2D,
                    slot.texture,
                    0,
                );
                let fb_status = gl::epoxy_glCheckFramebufferStatus(GL_FRAMEBUFFER);
                let alloc_err = gl::epoxy_glGetError();
                if slot.texture == 0
                    || slot.framebuffer == 0
                    || fb_status != GL_FRAMEBUFFER_COMPLETE
                    || alloc_err != GL_NO_ERROR
                {
                    self.error_stage = if fb_status != GL_FRAMEBUFFER_COMPLETE {
                        2
                    } else {
                        1
                    };
                    self.gl_error = alloc_err;
                    self.lost = true;
                    return LightningGdiGpuResult::Lost;
                }
            }
        }

        let (result, _) = gpu.copy_regions_for_publication(
            slot.framebuffer,
            frame.width,
            frame.height,
            plan.damage.slices(),
        );
        if result != LightningGdiGpuResult::Pending {
            return result;
        }
        let fence_err = unsafe {
            slot.copy = gl::epoxy_glFenceSync(GL_SYNC_GPU_COMMANDS_COMPLETE, 0);
            gl::epoxy_glFlush();
            gl::epoxy_glGetError()
        };
        slot.state = SlotState::Copying;
        slot.cancelled = false;
        self.pending = Some(index);
        if slot.copy.is_null() || fence_err != GL_NO_ERROR {
            self.error_stage = 3;
            self.gl_error = fence_err;
            self.lost = true;
            return LightningGdiGpuResult::Lost;
        }
        if !self.history.accepted(&plan) {
            self.lost = true;
            return LightningGdiGpuResult::Lost;
        }
        slot.frame = *frame;
        slot.full_copy = plan.full;
        slot.copied_pixels = plan.damage.pixels();
        slot.damage_pixels = plan.observed_damage.pixels();
        self.next_slot = (index + 1) % PUBLICATION_SLOTS;
        LightningGdiGpuResult::Pending
    }

    fn fill_diagnostics(&self, diagnostics: &mut LightningGdiGpuDiagnostics) {
        diagnostics.publication_copied_pixels = self.copied_pixels;
        diagnostics.publication_copied_bytes = self.copied_bytes;
        diagnostics.publication_full_snapshots = self.full_snapshots;
        diagnostics.publication_partial_snapshots = self.partial_snapshots;
        diagnostics.publication_damage_pixels = self.damage_pixels;
    }

    fn error(&self) -> (u32, u32) {
        (self.error_stage, self.gl_error)
    }

    fn share_fence(&self) -> *mut c_void {
        self.share_fence
    }

    fn ready(&self) -> Option<(LightningGdiGpuImage, LightningGdiFrame)> {
        if self.lost {
            return None;
        }
        let idx = self.pending?;
        let slot = &self.slots[idx];
        if slot.state != SlotState::Ready || slot.cancelled {
            return None;
        }
        Some((
            LightningGdiGpuImage {
                texture: slot.texture,
                framebuffer: slot.framebuffer,
                width: slot.frame.width,
                height: slot.frame.height,
                y_0_top: false,
            },
            slot.frame,
        ))
    }

    fn commit(&mut self, fences: &[*mut c_void], mut success: bool) -> bool {
        if !self.is_current() {
            return false;
        }
        let Some(pending) = self.pending else {
            return false;
        };
        if self.slots[pending].state != SlotState::Ready {
            return false;
        }
        success = self.retire(fences, success);
        self.slots[pending].state = if success {
            SlotState::Current
        } else {
            SlotState::Quarantined
        };
        self.current = Some(pending);
        self.pending = None;
        self.detached = false;
        success
    }

    fn detach(&mut self, fences: &[*mut c_void], mut success: bool) -> bool {
        if !self.is_current() {
            return false;
        }
        success = self.retire(fences, success);
        self.detached = success;
        success
    }

    fn cancel(&mut self) {
        if !self.history.cancel() {
            self.lost = true;
        }
        if let Some(pending) = self.pending {
            self.slots[pending].cancelled = true;
            if self.slots[pending].state == SlotState::Ready {
                self.slots[pending].state = SlotState::Free;
                self.pending = None;
            }
        }
    }

    fn has_current(&self) -> bool {
        self.current.is_some()
    }

    fn needs_poll(&self) -> bool {
        self.slots
            .iter()
            .any(|s| matches!(s.state, SlotState::Copying | SlotState::Retired))
    }

    fn delete_detached(mut self) -> Result<(), Self> {
        if !self.detached || self.lost || (self.context != EGL_NO_CONTEXT && !self.is_current()) {
            return Err(self);
        }
        self.destroy_gl_objects();
        Ok(())
    }
}

// ── C ABI exports (`include/hw/lightning/lightning-gdi-publication.h`) ──────

#[unsafe(no_mangle)]
pub extern "C" fn lightning_gdi_publication_new() -> *mut LightningGdiPublication {
    Box::into_raw(Box::new(LightningGdiPublication::new()))
}

/// # Safety
/// `publication` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_publication_prepare(
    publication: *mut LightningGdiPublication,
) -> LightningGdiGpuResult {
    let Some(p) = (unsafe { publication.as_mut() }) else {
        return LightningGdiGpuResult::Invalid;
    };
    p.prepare()
}

/// # Safety
/// Pointer arguments must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_publication_begin(
    publication: *mut LightningGdiPublication,
    gpu: *mut LightningGdiGpu,
    frame: *const LightningGdiFrame,
) -> LightningGdiGpuResult {
    let (Some(p), Some(g), Some(f)) = (
        unsafe { publication.as_mut() },
        unsafe { gpu.as_mut() },
        unsafe { frame.as_ref() },
    ) else {
        return LightningGdiGpuResult::Invalid;
    };
    p.begin(g, f)
}

/// # Safety
/// `publication` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_publication_poll(
    publication: *mut LightningGdiPublication,
) -> LightningGdiGpuResult {
    let Some(p) = (unsafe { publication.as_mut() }) else {
        return LightningGdiGpuResult::Invalid;
    };
    p.poll()
}

/// # Safety
/// Pointer arguments must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_publication_diagnostics(
    publication: *const LightningGdiPublication,
    diagnostics: *mut LightningGdiGpuDiagnostics,
) {
    if let (Some(p), Some(d)) = (unsafe { publication.as_ref() }, unsafe {
        diagnostics.as_mut()
    }) {
        p.fill_diagnostics(d);
    }
}

/// # Safety
/// Pointer arguments must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_publication_error(
    publication: *const LightningGdiPublication,
    stage: *mut u32,
    gl_error: *mut u32,
) {
    let (s, e) = unsafe { publication.as_ref() }.map_or((0, 0), GdiPublicationOps::error);
    if let Some(out) = unsafe { stage.as_mut() } {
        *out = s;
    }
    if let Some(out) = unsafe { gl_error.as_mut() } {
        *out = e;
    }
}

/// # Safety
/// `publication` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_publication_share_fence(
    publication: *const LightningGdiPublication,
) -> *mut c_void {
    unsafe { publication.as_ref() }.map_or(core::ptr::null_mut(), GdiPublicationOps::share_fence)
}

/// # Safety
/// Pointer arguments must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_publication_ready(
    publication: *const LightningGdiPublication,
    image: *mut LightningGdiGpuImage,
    frame: *mut LightningGdiFrame,
) -> bool {
    let (Some(p), Some(img_out), Some(frame_out)) = (
        unsafe { publication.as_ref() },
        unsafe { image.as_mut() },
        unsafe { frame.as_mut() },
    ) else {
        return false;
    };
    let Some((img, f)) = p.ready() else {
        return false;
    };
    *img_out = img;
    *frame_out = f;
    true
}

/// # Safety
/// `fences` must be readable for `count` items when `count > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_publication_commit(
    publication: *mut LightningGdiPublication,
    fences: *const *mut c_void,
    count: usize,
    success: bool,
) -> bool {
    let Some(p) = (unsafe { publication.as_mut() }) else {
        return false;
    };
    if count > LIGHTNING_GDI_PUBLICATION_CONSUMERS || (count != 0 && fences.is_null()) {
        p.lost = true;
        return false;
    }
    let slice = if count == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(fences, count) }
    };
    p.commit(slice, success)
}

/// # Safety
/// `fences` must be readable for `count` items when `count > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_publication_detach(
    publication: *mut LightningGdiPublication,
    fences: *const *mut c_void,
    count: usize,
    success: bool,
) -> bool {
    let Some(p) = (unsafe { publication.as_mut() }) else {
        return false;
    };
    if count > LIGHTNING_GDI_PUBLICATION_CONSUMERS || (count != 0 && fences.is_null()) {
        p.lost = true;
        return false;
    }
    let slice = if count == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(fences, count) }
    };
    p.detach(slice, success)
}

/// # Safety
/// `publication` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_publication_cancel(
    publication: *mut LightningGdiPublication,
) {
    if let Some(p) = unsafe { publication.as_mut() } {
        p.cancel();
    }
}

/// # Safety
/// `publication` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_publication_has_current(
    publication: *const LightningGdiPublication,
) -> bool {
    unsafe { publication.as_ref() }.is_some_and(GdiPublicationOps::has_current)
}

/// # Safety
/// `publication` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_publication_pending(
    publication: *const LightningGdiPublication,
) -> bool {
    unsafe { publication.as_ref() }.is_some_and(LightningGdiPublication::pending)
}

/// # Safety
/// `publication` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_publication_needs_poll(
    publication: *const LightningGdiPublication,
) -> bool {
    unsafe { publication.as_ref() }.is_some_and(GdiPublicationOps::needs_poll)
}

/// # Safety
/// `publication` must be null or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_publication_idle(
    publication: *const LightningGdiPublication,
) -> bool {
    unsafe { publication.as_ref() }.is_some_and(LightningGdiPublication::idle)
}

/// # Safety
/// `publication` must be null or returned by `lightning_gdi_publication_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_publication_release(
    publication: *mut LightningGdiPublication,
) -> LightningGdiGpuResult {
    let Some(p) = (unsafe { publication.as_mut() }) else {
        return LightningGdiGpuResult::Invalid;
    };
    let res = p.poll();
    if res != LightningGdiGpuResult::Ready {
        return res;
    }
    if !p.idle() {
        return LightningGdiGpuResult::Busy;
    }
    p.destroy_gl_objects();
    unsafe { drop(Box::from_raw(publication)) };
    LightningGdiGpuResult::Ready
}

/// # Safety
/// `publication` must be null or returned by `lightning_gdi_publication_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_gdi_publication_delete_detached(
    publication: *mut LightningGdiPublication,
) -> bool {
    let Some(p) = (unsafe { publication.as_mut() }) else {
        return false;
    };
    if !p.detached || p.lost || (p.context != EGL_NO_CONTEXT && !p.is_current()) {
        return false;
    }
    p.destroy_gl_objects();
    unsafe { drop(Box::from_raw(publication)) };
    true
}
