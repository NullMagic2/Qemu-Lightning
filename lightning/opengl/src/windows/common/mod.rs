// Module: qemu_lightning.opengl.windows.common
// Purpose: Shared pure-Rust code across Windows versions (WSI bridge, ICD runtime, lifecycle state, barrier, callouts).
// Created: 2026-12-25

pub mod callouts;
pub mod icd_runtime;
pub mod queue_barrier;
pub mod runtime_lifecycle;
pub mod wsi_bridge;
