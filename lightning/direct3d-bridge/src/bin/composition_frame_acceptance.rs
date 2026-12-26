//! Module: lightning.direct3d_bridge.composition_frame_acceptance
//! Purpose: Pure-Rust replacement for `composition_frame_acceptance.cpp`.
//! Created: 2026-12-25
//! Architecture: Exercises DirectComposition commit cadence, `WaitForCommitCompletion`,
//! `GetFrameStatistics`, and `DwmFlush` on Lightning (`0x1234:0x11F1`) or `--warp`.

use core::ffi::c_void;
use std::{env, fs::File, io::Write, process::ExitCode};

use lightning_direct3d_bridge::{
    d3d_common::{
        dcomp_create_device, dev_get_device_removed_reason, dwm_flush, open_d3d11_device,
    },
    win_ffi::*,
};

const FRAME_ITERATIONS: u32 = 10;

struct FrameRunner {
    failures: u32,
    log: Option<File>,
}

impl FrameRunner {
    fn new(log_path: &str) -> Self {
        Self {
            failures: 0,
            log: File::create(log_path).ok(),
        }
    }
    fn emit(&mut self, line: &str) {
        println!("{line}");
        if let Some(f) = self.log.as_mut() {
            let _ = writeln!(f, "{line}");
        }
    }
    fn check(&mut self, hr: HRESULT, phase: &str) -> bool {
        let ok = succeeded(hr);
        if !ok {
            self.failures += 1;
        }
        self.emit(&format!(
            "{} {phase}={:08x}",
            if ok { "PASS" } else { "FAIL" },
            hr as u32
        ));
        ok
    }
}

fn run() -> u8 {
    let warp = env::args().any(|a| a == "--warp");
    let mut r = FrameRunner::new(if warp {
        "C:\\Users\\Public\\QemuLightning-frame-warp.txt"
    } else {
        "C:\\Users\\Public\\QemuLightning-frame-hardware.txt"
    });

    let levels = [D3D_FEATURE_LEVEL_10_1];
    let (_factory, _adapter, device, _achieved, _context) =
        match open_d3d11_device(warp, D3D11_CREATE_DEVICE_BGRA_SUPPORT, &levels) {
            Ok(v) => v,
            Err(hr) => {
                r.check(hr, "device");
                return 1;
            }
        };
    let dxgi: ComPtr<IDXGIDevice> = match device.query_interface(&IID_IDXGI_DEVICE) {
        Ok(d) => d,
        Err(hr) => {
            r.check(hr, "dxgi_device");
            return 2;
        }
    };
    let comp = match dcomp_create_device(dxgi.as_ptr() as *mut c_void) {
        Ok(c) => c,
        Err(hr) => {
            r.check(hr, "composition_device");
            return 3;
        }
    };

    // IDCompositionDevice vtable: [3] Commit, [4] WaitForCommitCompletion, [5] GetFrameStatistics.
    let (commit, wait_commit, get_stats): (
        unsafe extern "system" fn(*mut c_void) -> HRESULT,
        unsafe extern "system" fn(*mut c_void) -> HRESULT,
        unsafe extern "system" fn(*mut c_void, *mut DCOMPOSITION_FRAME_STATISTICS) -> HRESULT,
    ) = unsafe {
        let p = comp.as_ptr() as *mut c_void;
        (com_vtbl_slot(p, 3), com_vtbl_slot(p, 4), com_vtbl_slot(p, 5))
    };

    let mut last_time = 0i64;
    for i in 0..FRAME_ITERATIONS {
        unsafe {
            let p = comp.as_ptr() as *mut c_void;
            r.check(commit(p), "commit");
            r.check(wait_commit(p), "wait_commit");
            r.check(dwm_flush(), "dwm_flush");
            let mut stats = DCOMPOSITION_FRAME_STATISTICS::default();
            if r.check(get_stats(p, &mut stats), "frame_statistics") {
                if stats.currentTime.quad_part < last_time {
                    r.failures += 1;
                    r.emit(&format!(
                        "FAIL frame_time_regressed iter={i} prev={last_time} curr={}",
                        stats.currentTime.quad_part
                    ));
                }
                last_time = stats.currentTime.quad_part;
                r.emit(&format!(
                    "FRAME iter={i} rate={}/{} freq={} current={}",
                    stats.currentCompositionRate.Numerator,
                    stats.currentCompositionRate.Denominator,
                    stats.timeFrequency.quad_part,
                    stats.currentTime.quad_part
                ));
            }
        }
    }

    let reason = dev_get_device_removed_reason(&device) as u32;
    r.emit(&format!(
        "DONE failures={} reason={reason:08x} warp={}",
        r.failures,
        u32::from(warp)
    ));
    if r.failures != 0 { 4 } else { 0 }
}

fn main() -> ExitCode {
    ExitCode::from(run())
}
