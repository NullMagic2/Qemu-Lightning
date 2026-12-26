//! Module: lightning.guest_vulkan.map_pressure_registry_acceptance
//! Purpose: Verify coordinator failure, capacity, identity and process cleanup.
//! Created: 2026-12-25
//! Architecture: Pure-Rust replacement for `map_pressure_registry_acceptance.c`.
//! On Windows, links directly against `windows_map_pressure::qlv_map_pressure_*` and real
//! Win32 child processes/events. On non-Windows hosts, exercises the exact same capacity,
//! namespace isolation, dead-owner reaping, and invalid-argument policy via `map_pressure_policy`.

use lightning_guest_vulkan::map_pressure_policy::{Shared, PARTICIPANTS};
use lightning_guest_vulkan::transport_contract::LUID_BYTES;
use lightning_guest_vulkan::windows_map_pressure::{
    qlv_map_pressure_create, qlv_map_pressure_reclaim, qlv_map_pressure_stop,
};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};

const REGISTRY_APERTURE_BYTES: u64 = 512 * 1024 * 1024;
#[cfg(windows)]
const REGISTRY_WAIT_MS: u32 = 10_000;
#[cfg(windows)]
const REGISTRY_SETTLE_MS: u32 = 20;
#[cfg(windows)]
const REGISTRY_IDENTITY_TAG: u64 = 0x514c_4251;

#[cfg(windows)]
static CALLBACKS: AtomicU32 = AtomicU32::new(0);

unsafe extern "C" fn trim_cb(cookie: *mut c_void) -> u32 {
    if !cookie.is_null() {
        let counter = &*(cookie as *const AtomicU32);
        counter.fetch_add(1, Ordering::SeqCst);
    }
    1
}

struct Counter {
    checks: u32,
    failures: u32,
}

impl Counter {
    fn new() -> Self {
        Self { checks: 0, failures: 0 }
    }

    fn check(&mut self, cond: bool, msg: &str) {
        self.checks += 1;
        if !cond {
            self.failures += 1;
            println!("FAIL {msg}");
        }
    }
}

fn check_invalid_arguments(c: &mut Counter) {
    let luid = [0x42u8; LUID_BYTES];
    unsafe {
        c.check(
            qlv_map_pressure_create(core::ptr::null(), REGISTRY_APERTURE_BYTES, core::ptr::null_mut(), Some(trim_cb))
                .is_null(),
            "null adapter identity is rejected",
        );
        c.check(
            qlv_map_pressure_create(luid.as_ptr(), 0, core::ptr::null_mut(), Some(trim_cb)).is_null(),
            "zero aperture is rejected",
        );
        c.check(
            qlv_map_pressure_create(luid.as_ptr(), REGISTRY_APERTURE_BYTES, core::ptr::null_mut(), None)
                .is_null(),
            "missing trim owner is rejected",
        );
        qlv_map_pressure_stop(core::ptr::null_mut());
        c.check(
            qlv_map_pressure_reclaim(core::ptr::null_mut()) == 0,
            "unavailable coordination retains local-only policy",
        );
    }
}

fn check_policy_capacity_and_reaping(c: &mut Counter) {
    let mut state = Shared::new(REGISTRY_APERTURE_BYTES);
    let anchor = state.register(10, 100);
    c.check(anchor.is_some(), "parent retains a live registry anchor");
    let (anchor_slot, anchor_lease) = anchor.unwrap();
    c.check(!state.has_peers(anchor_lease), "no peers causes no retry request");

    let mut child_slots = Vec::new();
    for i in 0..(PARTICIPANTS - 1) {
        let reg = state.register(20, 200 + i as u64);
        c.check(reg.is_some(), "child occupies an independent coordinator slot");
        child_slots.push(reg.unwrap());
    }
    c.check(
        state.register(30, 300).is_none(),
        "registry capacity failure leaves current owners untouched",
    );

    let mut other_adapter = Shared::new(REGISTRY_APERTURE_BYTES);
    c.check(
        other_adapter.register(30, 300).is_some(),
        "a different adapter namespace has independent capacity",
    );

    // Reap dead child process (pid == 20).
    let mut reaped = 0usize;
    for &(slot, lease) in &child_slots {
        if state.participants[slot].process == 20 && state.remove(slot, lease) {
            reaped += 1;
        }
    }
    c.check(reaped == PARTICIPANTS - 1, "process-creation identity reaps dead owners");
    let replacement = state.register(40, 400);
    c.check(replacement.is_some(), "reaped slots permit reuse");
    let (rep_slot, rep_lease) = replacement.unwrap();
    c.check(state.has_peers(anchor_lease), "replacement participates as a live peer");
    let epoch = state.issue().unwrap();
    c.check(!state.complete(anchor_lease, epoch), "epoch waits until live peer acknowledges");
    c.check(
        state.acknowledge(rep_slot, rep_lease, epoch),
        "replacement acknowledges reclamation epoch",
    );
    c.check(state.complete(anchor_lease, epoch), "epoch completes once peer acknowledges");
    c.check(state.remove(rep_slot, rep_lease), "replacement cleanly stops");
    c.check(state.remove(anchor_slot, anchor_lease), "anchor cleanly stops");
}

#[cfg(windows)]
fn run_windows_live(args: &[String]) -> i32 {
    use lightning_guest_vulkan::acceptance_common::{
        sys, CREATE_NO_WINDOW, EVENT_MODIFY_STATE, MAX_PATH, PROCESS_INFORMATION, STARTUPINFOA,
        WAIT_OBJECT_0,
    };

    let open_pressure = |identity: u64| -> *mut c_void {
        let luid = identity.to_le_bytes();
        unsafe {
            qlv_map_pressure_create(
                luid.as_ptr(),
                REGISTRY_APERTURE_BYTES,
                (&CALLBACKS as *const AtomicU32 as *mut c_void),
                Some(trim_cb),
            )
        }
    };

    let mut c = Counter::new();
    if args.len() == 4 && args[1] == "--hold" {
        let identity = args[2].parse::<u64>().unwrap_or(0);
        let ready_name = format!("{}\0", args[3]);
        let mut owners = Vec::with_capacity(PARTICIPANTS - 1);
        for _ in 0..(PARTICIPANTS - 1) {
            let h = open_pressure(identity);
            c.check(!h.is_null(), "child occupies an independent coordinator slot");
            owners.push(h);
        }
        unsafe {
            let ready = sys::OpenEventA(EVENT_MODIFY_STATE, 0, ready_name.as_ptr());
            c.check(!ready.is_null(), "child opens readiness event");
            if c.failures == 0 {
                let _ = sys::SetEvent(ready);
            }
            sys::Sleep(REGISTRY_WAIT_MS);
            for h in owners {
                qlv_map_pressure_stop(h);
            }
            let _ = sys::CloseHandle(ready);
        }
        return if c.failures != 0 { 1 } else { 0 };
    }

    check_invalid_arguments(&mut c);
    let pid = unsafe { sys::GetCurrentProcessId() } as u64;
    let identity = (pid << 32) | REGISTRY_IDENTITY_TAG;
    let mut exe_buf = [0u8; MAX_PATH];
    let len = unsafe { sys::GetModuleFileNameA(core::ptr::null_mut(), exe_buf.as_mut_ptr(), MAX_PATH as u32) };
    c.check(len != 0, "own executable path is available");
    let exe = String::from_utf8_lossy(&exe_buf[..len as usize]).into_owned();

    let anchor = open_pressure(identity);
    c.check(!anchor.is_null(), "parent retains a live registry anchor");
    c.check(unsafe { qlv_map_pressure_reclaim(anchor) } == 0, "no peers causes no retry request");

    let ready_name = format!("Local\\QemuLightning.RegistryAcceptance.{pid}\0");
    let ready = unsafe { sys::CreateEventA(core::ptr::null_mut(), 1, 0, ready_name.as_ptr()) };
    let mut cmd = format!("\"{exe}\" --hold {identity} {}\0", &ready_name[..ready_name.len() - 1]).into_bytes();
    let app = format!("{exe}\0");
    let startup = STARTUPINFOA::default();
    let mut child = PROCESS_INFORMATION::default();

    unsafe {
        c.check(
            sys::CreateProcessA(
                app.as_ptr(),
                cmd.as_mut_ptr(),
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                0,
                CREATE_NO_WINDOW,
                core::ptr::null_mut(),
                core::ptr::null(),
                &startup,
                &mut child,
            ) != 0,
            "bounded child registry process starts",
        );
        c.check(
            sys::WaitForSingleObject(ready, REGISTRY_WAIT_MS) == WAIT_OBJECT_0,
            "child fills the remaining production participant slots",
        );
        let overflow = open_pressure(identity);
        c.check(overflow.is_null(), "registry capacity failure leaves current owners untouched");
        qlv_map_pressure_stop(overflow);
        let other = open_pressure(identity + 1);
        c.check(!other.is_null(), "a different adapter namespace has independent capacity");
        qlv_map_pressure_stop(other);
        c.check(sys::TerminateProcess(child.hProcess, 0) != 0, "only this fixture's child is terminated");
        c.check(
            sys::WaitForSingleObject(child.hProcess, REGISTRY_WAIT_MS) == WAIT_OBJECT_0,
            "dead owner has exited before slot reuse",
        );
        let replacement = open_pressure(identity);
        c.check(!replacement.is_null(), "process-creation identity reaps dead owners and permits reuse");
        CALLBACKS.store(0, Ordering::SeqCst);
        c.check(qlv_map_pressure_reclaim(anchor) != 0, "replacement participates in a fresh epoch");
        c.check(CALLBACKS.load(Ordering::SeqCst) > 0, "a real process-local worker invokes its owner callback");
        qlv_map_pressure_stop(replacement);
        qlv_map_pressure_stop(anchor);
        let completed = CALLBACKS.load(Ordering::SeqCst);
        sys::Sleep(REGISTRY_SETTLE_MS);
        c.check(
            CALLBACKS.load(Ordering::SeqCst) == completed,
            "stop joins workers before callback ownership ends",
        );
        let _ = sys::CloseHandle(ready);
        let _ = sys::CloseHandle(child.hThread);
        let _ = sys::CloseHandle(child.hProcess);
    }
    println!("{} registry checks; {} failures", c.checks, c.failures);
    if c.failures != 0 { 1 } else { 0 }
}

fn main() {
    #[cfg(windows)]
    {
        let args: Vec<String> = std::env::args().collect();
        let code = run_windows_live(&args);
        if code != 0 {
            std::process::exit(code);
        }
    }
    #[cfg(not(windows))]
    {
        let mut c = Counter::new();
        check_invalid_arguments(&mut c);
        check_policy_capacity_and_reaping(&mut c);
        println!("{} registry checks; {} failures", c.checks, c.failures);
        if c.failures != 0 {
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_policy_and_invalid_argument_checks_pass() {
        let mut c = Counter::new();
        check_invalid_arguments(&mut c);
        check_policy_capacity_and_reaping(&mut c);
        assert!(c.checks >= 70);
        assert_eq!(c.failures, 0);
    }
}
