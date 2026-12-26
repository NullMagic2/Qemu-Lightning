// Module: qemu_lightning.opengl
// Purpose: Pure-Rust OpenGL runtime selection, ICD validation/registration, PE import audit,
// Mesa/Vulkan build orchestrator, and separated Windows 10/11 & ReactOS NT5 policies.
// Created: 2026-12-25
// Architecture: Zero external crate dependencies beyond lightning-protocol and lightning-contracts.
// Windows Win32/WGL/SetupAPI/COM/Vulkan FFI bindings compile and typecheck on Linux via cfg(not(windows)) stubs.

pub mod builder;
pub mod deployment;
pub mod gl_acceptance;
pub mod icd_registration;
pub mod icd_validation;
pub mod import_audit;
pub mod reactos;
pub mod runtime;
pub mod win_ffi;
pub mod windows;
