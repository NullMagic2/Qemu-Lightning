//! Module: lightning.direct3d_bridge
//! Purpose: Shared pure-Rust library for Direct3D bridge acceptance fixtures,
//! Vulkan capability probing, legacy 32-bit WOW64 installation/launching, and DXVK packaging.
//! Created: 2026-12-25
//! Architecture: Unifies all Win32/DXGI/D3D11/D2D/DComp/D3D8/D3DKMT/Vulkan ABI bindings,
//! analytic pixel verification, DXVK requirement parsing, manifest SHA-256 verification,
//! and packaging utilities so every bridge binary stays small and duplication-free.

pub mod d3d_common;
pub mod installer;
pub mod packaging;
pub mod pixel_verify;
pub mod requirements;
pub mod vulkan_probe;
pub mod win_ffi;
