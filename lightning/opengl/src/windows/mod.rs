// Module: qemu_lightning.opengl.windows
// Purpose: Versioned Windows OpenGL support (common NT 6.x–11 base + win10/win11 version modules).
// Created: 2026-12-25
// Architecture: Shared Windows code lives in `common`; version-specific policies and Mesa overrides
// live in `win10`, `win11`, and future older-Windows modules (`win7`, `win8`, etc.).

pub mod common;
pub mod win10;
pub mod win11;

pub use common::{callouts, queue_barrier};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowsVersion {
    Win7,
    Win8,
    Win10,
    Win11,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowsCapabilities {
    pub version: WindowsVersion,
    pub dir_name: &'static str,
    pub mesa_min_windows_version: &'static str,
    pub supports_dxgi_1_2: bool,
    pub supports_direct_composition: bool,
    pub supports_explicit_lifecycle: bool,
    pub supports_experimental_msaa16: bool,
}

impl WindowsVersion {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "win7" => Some(Self::Win7),
            "win8" => Some(Self::Win8),
            "win10" => Some(Self::Win10),
            "win11" => Some(Self::Win11),
            _ => None,
        }
    }

    pub const fn capabilities(self) -> WindowsCapabilities {
        match self {
            Self::Win7 => WindowsCapabilities {
                version: Self::Win7,
                dir_name: "win7",
                mesa_min_windows_version: "7",
                supports_dxgi_1_2: false,
                supports_direct_composition: false,
                supports_explicit_lifecycle: false,
                supports_experimental_msaa16: false,
            },
            Self::Win8 => WindowsCapabilities {
                version: Self::Win8,
                dir_name: "win8",
                mesa_min_windows_version: "8",
                supports_dxgi_1_2: true,
                supports_direct_composition: true,
                supports_explicit_lifecycle: true,
                supports_experimental_msaa16: false,
            },
            Self::Win10 => win10::CAPABILITIES,
            Self::Win11 => win11::CAPABILITIES,
        }
    }

    /// Version-specific Mesa patches layered on top of `windows/common/`.
    pub const fn extra_patches(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Win7 | Self::Win8 => &[],
            Self::Win10 => win10::EXTRA_PATCHES,
            Self::Win11 => win11::EXTRA_PATCHES,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_version_capabilities_are_layered_cleanly() {
        let w7 = WindowsVersion::Win7.capabilities();
        assert!(!w7.supports_dxgi_1_2);
        assert_eq!(w7.mesa_min_windows_version, "7");

        let w10 = WindowsVersion::Win10.capabilities();
        assert!(w10.supports_dxgi_1_2);
        assert!(w10.supports_direct_composition);
        assert!(w10.supports_explicit_lifecycle);
        assert!(!w10.supports_experimental_msaa16);

        let w11 = WindowsVersion::Win11.capabilities();
        assert!(w11.supports_experimental_msaa16);
        assert_eq!(WindowsVersion::Win11.extra_patches().len(), 1);
    }
}
