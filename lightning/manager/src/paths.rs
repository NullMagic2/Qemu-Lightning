//! Module: lightning.manager.paths
//! Purpose: Locate the user's configuration directory by the XDG rules.
//! Created: 2026-12-25
//! Architecture: No toolkit dependency, so settings load before a display opens.
use std::path::PathBuf;

pub fn configuration() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        })
}
