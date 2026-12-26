//! Module: lightning.display
//! Purpose: Pure-Rust QEMU Lightning display engine (CPU damage, cursor plane, presentation
//!          receipts, GTK damage planner, and GDI GPU offload runtime).
//! Created: 2026-12-25
//! Architecture: Replaces all C++17 static libraries under `lightning/display/` with one
//! cohesive Rust crate linked into QEMU via `liblightning-qemu.a`.

#![crate_name = "lightning_display"]

pub mod cadence;
pub mod cursor_policy;
pub mod gdi_controller;
pub mod gdi_damage;
pub mod gdi_protocol;
pub mod gdi_runtime;
pub mod gtk_damage;
pub mod present;
pub mod receipts;
pub mod types;

#[cfg(feature = "opengl")]
pub mod cursor_gpu;
#[cfg(feature = "opengl")]
pub mod gdi_gpu;
#[cfg(feature = "opengl")]
pub mod gdi_publication;
#[cfg(feature = "opengl")]
pub mod gl;
#[cfg(feature = "opengl")]
pub mod gl_area_bridge;

#[cfg(test)]
mod tests;

/// Re-exports every `extern "C"` symbol for `lightning/qemu_staticlib.rs`.
pub mod ffi {
    pub use crate::cadence::{
        lightning_display_advance_deadline, lightning_display_refresh_period,
    };
    pub use crate::gdi_controller::{
        lightning_gdi_controller_frame, lightning_gdi_controller_free,
        lightning_gdi_controller_held, lightning_gdi_controller_needs_work,
        lightning_gdi_controller_needs_work_beyond_hold, lightning_gdi_controller_new,
        lightning_gdi_controller_present_counts, lightning_gdi_controller_published,
        lightning_gdi_controller_read, lightning_gdi_controller_request_reset,
        lightning_gdi_controller_reset_complete,
        lightning_gdi_controller_retire_after_context_destroy,
        lightning_gdi_controller_set_available, lightning_gdi_controller_set_external_available,
        lightning_gdi_controller_set_mailbox, lightning_gdi_controller_snapshot,
        lightning_gdi_controller_snapshot_current, lightning_gdi_controller_write,
    };
    pub use crate::gtk_damage::{
        lightning_gtk_damage_add_framebuffer, lightning_gtk_damage_add_source,
        lightning_gtk_damage_commit, lightning_gtk_damage_free, lightning_gtk_damage_invalidate,
        lightning_gtk_damage_new, lightning_gtk_damage_plan, lightning_gtk_damage_queue_full,
        lightning_gtk_damage_request,
    };
    pub use crate::present::{
        lightning_cursor_canvas_point, lightning_cursor_host_canvas,
        lightning_cursor_host_complete, lightning_cursor_host_copy,
        lightning_cursor_host_detached, lightning_cursor_host_diagnostics,
        lightning_cursor_host_fault, lightning_cursor_host_faults, lightning_cursor_host_free,
        lightning_cursor_host_new, lightning_cursor_host_read, lightning_cursor_host_reset,
        lightning_cursor_host_retry, lightning_cursor_host_set_faults,
        lightning_cursor_host_ui_rejected, lightning_cursor_host_view,
        lightning_cursor_host_write, lightning_cursor_rgba, lightning_cursor_scaled_shape,
        lightning_cursor_viewport, lightning_display_cursor_exact,
        lightning_display_cursor_position, lightning_display_host_complete,
        lightning_display_host_copy, lightning_display_host_cursor_published,
        lightning_display_host_deadline, lightning_display_host_diagnostics,
        lightning_display_host_free, lightning_display_host_new, lightning_display_host_pending,
        lightning_display_host_read, lightning_display_host_refresh, lightning_display_host_reject,
        lightning_display_host_reset, lightning_display_host_submit, lightning_display_host_view,
        lightning_display_host_write,
    };
    pub use crate::receipts::{
        lightning_presentation_begin, lightning_presentation_cancel, lightning_presentation_commit,
        lightning_presentation_consumed, lightning_presentation_free, lightning_presentation_join,
        lightning_presentation_leave, lightning_presentation_new, lightning_presentation_replay,
        lightning_presentation_status,
    };

    #[cfg(feature = "opengl")]
    pub use crate::cursor_gpu::{
        lightning_cursor_gpu_abandon_after_context_destroy, lightning_cursor_gpu_damage,
        lightning_cursor_gpu_detached, lightning_cursor_gpu_diagnostics, lightning_cursor_gpu_draw,
        lightning_cursor_gpu_move, lightning_cursor_gpu_new, lightning_cursor_gpu_poll,
        lightning_cursor_gpu_prepare, lightning_cursor_gpu_published, lightning_cursor_gpu_release,
        lightning_cursor_gpu_texture,
    };
    #[cfg(feature = "opengl")]
    pub use crate::gdi_controller::{
        lightning_gdi_controller_pump, lightning_gdi_controller_pump_holding,
    };
    #[cfg(feature = "opengl")]
    pub use crate::gdi_gpu::{
        lightning_gdi_gpu_blend, lightning_gdi_gpu_checkpoint,
        lightning_gdi_gpu_context_hardware, lightning_gdi_gpu_copy,
        lightning_gdi_gpu_copy_for_publication, lightning_gdi_gpu_copy_regions_for_publication,
        lightning_gdi_gpu_diagnostics, lightning_gdi_gpu_external_available,
        lightning_gdi_gpu_external_image, lightning_gdi_gpu_fill,
        lightning_gdi_gpu_forget_after_context_destroy, lightning_gdi_gpu_gradient,
        lightning_gdi_gpu_image, lightning_gdi_gpu_initialize, lightning_gdi_gpu_new,
        lightning_gdi_gpu_poll, lightning_gdi_gpu_raster, lightning_gdi_gpu_readback_begin,
        lightning_gdi_gpu_readback_copy, lightning_gdi_gpu_release, lightning_gdi_gpu_reset,
        lightning_gdi_gpu_rop3, lightning_gdi_gpu_select, lightning_gdi_gpu_set_external_lookup,
        lightning_gdi_gpu_surface_create, lightning_gdi_gpu_surface_destroy,
        lightning_gdi_gpu_upload,
    };
    #[cfg(feature = "opengl")]
    pub use crate::gdi_publication::{
        lightning_gdi_publication_begin, lightning_gdi_publication_cancel,
        lightning_gdi_publication_commit, lightning_gdi_publication_delete_detached,
        lightning_gdi_publication_detach, lightning_gdi_publication_diagnostics,
        lightning_gdi_publication_error, lightning_gdi_publication_has_current,
        lightning_gdi_publication_idle, lightning_gdi_publication_needs_poll,
        lightning_gdi_publication_new, lightning_gdi_publication_pending,
        lightning_gdi_publication_poll, lightning_gdi_publication_prepare,
        lightning_gdi_publication_ready, lightning_gdi_publication_release,
        lightning_gdi_publication_share_fence,
    };
    #[cfg(feature = "opengl")]
    pub use crate::gdi_runtime::{
        lightning_gdi_runtime_cancel, lightning_gdi_runtime_consumed,
        lightning_gdi_runtime_diagnostics, lightning_gdi_runtime_interrupt_reset,
        lightning_gdi_runtime_new, lightning_gdi_runtime_present_diagnostics,
        lightning_gdi_runtime_pump, lightning_gdi_runtime_read, lightning_gdi_runtime_release,
        lightning_gdi_runtime_set_external_lookup, lightning_gdi_runtime_set_mailbox,
        lightning_gdi_runtime_wake, lightning_gdi_runtime_write,
    };
    #[cfg(feature = "opengl")]
    pub use crate::gl_area_bridge::{
        lightning_gl_area_bridge_capture, lightning_gl_area_bridge_consumer_used,
        lightning_gl_area_bridge_has_consumer, lightning_gl_area_bridge_has_image,
        lightning_gl_area_bridge_import, lightning_gl_area_bridge_new,
        lightning_gl_area_bridge_release, lightning_gl_area_bridge_release_consumer,
        lightning_gl_area_bridge_retire, lightning_gl_area_bridge_stage,
        lightning_gl_area_bridge_supported,
    };
}
