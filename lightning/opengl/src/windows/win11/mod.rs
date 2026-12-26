// Module: qemu_lightning.opengl.windows.win11
// Purpose: Windows 11 (WDDM 3.x, DirectComposition/MPO, explicit lifecycle, opt-in MSAA16) profile.
// Created: 2026-12-25

use super::{WindowsCapabilities, WindowsVersion};

pub const CAPABILITIES: WindowsCapabilities = WindowsCapabilities {
    version: WindowsVersion::Win11,
    dir_name: "win11",
    mesa_min_windows_version: "10",
    supports_dxgi_1_2: true,
    supports_direct_composition: true,
    supports_explicit_lifecycle: true,
    supports_experimental_msaa16: true,
};

pub const EXTRA_PATCHES: &[(&str, &str)] = &[
    ("windows-msaa16.patch", "Experimental independent MSAA16 patch"),
];
