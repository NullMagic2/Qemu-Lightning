// Module: qemu_lightning.opengl.reactos
// Purpose: Pure-Rust ReactOS NT5 OpenGL/Vulkan policy, ICD bootstrap, CRT/condvar/phase/swap/exchange/WSI modules & tests.
// Created: 2026-12-25
// Architecture: Replaces legacy ReactOS C++ implementations and 2,196 lines of C++ unit tests.

pub mod condition_variable;
pub mod crt;
pub mod dxgi_factory;
pub mod frame_pipeline;
pub mod icd_bootstrap;
pub mod phase;
pub mod swap_interval;
pub mod venus_exchange;
pub mod wsi_policy;
