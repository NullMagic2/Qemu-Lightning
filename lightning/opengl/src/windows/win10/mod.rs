// Module: qemu_lightning.opengl.windows.win10
// Purpose: Windows 10 (WDDM 2.x, DXGI 1.2+, DirectComposition) OpenGL profile & version overrides.
// Created: 2026-12-25

use super::{WindowsCapabilities, WindowsVersion};

pub const CAPABILITIES: WindowsCapabilities = WindowsCapabilities {
    version: WindowsVersion::Win10,
    dir_name: "win10",
    mesa_min_windows_version: "10",
    supports_dxgi_1_2: true,
    supports_direct_composition: true,
    supports_explicit_lifecycle: true,
    supports_experimental_msaa16: false,
};

pub const EXTRA_PATCHES: &[(&str, &str)] = &[];
