// Module: qemu_lightning.opengl.reactos.swap_interval
// Purpose: Decode bounded WGL_SWAP_INTERVAL overrides and installed registry default swap intervals.
// Created: 2026-12-25
// Architecture: Pure-Rust replacement for reactos_swap_interval.cpp and reactos_swap_interval_tests.cpp.

use crate::runtime::{parse_swap_interval, MAXIMUM_SWAP_INTERVAL, MINIMUM_SWAP_INTERVAL};
use crate::win_ffi::sys;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwapSelection {
    pub configured: i32,
    pub selected_default: i32,
    pub effective: i32,
    pub registry_observed: bool,
    pub override_accepted: bool,
}

pub fn resolve_swap_interval(
    configured: i32,
    registry_default: Option<u32>,
    env_override: Option<&str>,
) -> SwapSelection {
    let (selected_default, registry_observed) = match registry_default {
        Some(v) if (MINIMUM_SWAP_INTERVAL as u32..=MAXIMUM_SWAP_INTERVAL as u32).contains(&v) => {
            (v as i32, true)
        }
        _ => (configured, false),
    };
    let (effective, override_accepted) = match env_override.and_then(parse_swap_interval) {
        Some(v) => (v, true),
        None => (selected_default, false),
    };
    SwapSelection {
        configured,
        selected_default,
        effective,
        registry_observed,
        override_accepted,
    }
}

pub fn format_swap_selection(sel: &SwapSelection) -> String {
    format!(
        "QLWGL configured_interval {} registry_default {} registry_observed {} override_accepted {} effective_interval {}\n",
        sel.configured,
        sel.selected_default,
        u32::from(sel.registry_observed),
        u32::from(sel.override_accepted),
        sel.effective
    )
}

static SWAP_TRACED: AtomicBool = AtomicBool::new(false);

#[no_mangle]
pub extern "C" fn ql_nt5_wgl_default_interval(configured: i32) -> i32 {
    let saved_error = unsafe { sys::GetLastError() };
    let env_val = std::env::var("WGL_SWAP_INTERVAL").ok();
    let selection = resolve_swap_interval(configured, None, env_val.as_deref());
    let mut msg = format_swap_selection(&selection).into_bytes();
    msg.push(0);
    unsafe {
        sys::OutputDebugStringA(msg.as_ptr());
        sys::SetLastError(saved_error);
    }
    selection.effective
}

#[no_mangle]
pub extern "C" fn ql_nt5_wgl_trace_swap(interval: i32, refresh: i32) {
    if SWAP_TRACED.swap(true, Ordering::Relaxed) {
        return;
    }
    let saved_error = unsafe { sys::GetLastError() };
    let mut msg = format!(
        "QLWGL actual_interval {interval} refresh_hz {refresh} software_pacer_enabled {}\n",
        u32::from(interval != 0)
    )
    .into_bytes();
    msg.push(0);
    unsafe {
        sys::OutputDebugStringA(msg.as_ptr());
        sys::SetLastError(saved_error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swap_interval_precedence_and_validation() {
        let base = resolve_swap_interval(1, None, None);
        assert_eq!(base.effective, 1);
        assert!(!base.registry_observed);
        assert!(!base.override_accepted);

        let reg = resolve_swap_interval(1, Some(0), None);
        assert_eq!(reg.effective, 0);
        assert!(reg.registry_observed);

        let invalid_reg = resolve_swap_interval(1, Some(5), None);
        assert_eq!(invalid_reg.effective, 1);
        assert!(!invalid_reg.registry_observed);

        let env_wins = resolve_swap_interval(1, Some(0), Some("3"));
        assert_eq!(env_wins.effective, 3);
        assert!(env_wins.registry_observed);
        assert!(env_wins.override_accepted);

        let malformed_env = resolve_swap_interval(1, Some(2), Some("99"));
        assert_eq!(malformed_env.effective, 2);
        assert!(!malformed_env.override_accepted);
    }
}
