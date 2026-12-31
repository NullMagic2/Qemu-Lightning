//! Module: lightning.manager.main
//! Purpose: Start the HexTk manager window or one of its headless modes.
//! Created: 2026-10-08
//! Architecture: Options choose the mode; every mode shares the backend of manager-core.
mod app;
mod attachments;
mod chooser;
mod clipboard;
mod corners;
mod display;
mod editor;
mod hexface;
mod i18n;
mod icons;
mod keys;
mod layers;
mod look;
mod machine_tools;
mod menu;
mod modal;
mod options;
mod pages;
mod paths;
mod photo_decoder;
mod screenshot;
mod seamless;
mod session;
mod shortcut;
mod sidebar;
mod sky;
mod start;
mod state;
mod storage;
#[cfg(test)]
mod tests;
mod tiles;
mod titlebar;
mod usb_icons;
mod widgets;
mod window;

pub(crate) use lightning_manager_core::{
    apps, backend, drag, model, runtime, transfers, usb, worker, APPLICATION_ID,
};
use options::Options;
use std::{
    io::Write,
    path::{Path, PathBuf},
};

/// A guest-agent client needs only the machine's identity.
fn agent(
    binaries: PathBuf,
    data: &Path,
    id: uuid::Uuid,
) -> anyhow::Result<lightning_manager_core::qga::Qga> {
    let runtime = runtime::Runtime::new(binaries, data)?;
    let mut machine = model::Machine::new(String::new());
    machine.id = id;
    runtime.qga(&machine)
}

fn run() -> anyhow::Result<()> {
    let options = Options::parse(std::env::args().skip(1))?;

    if options.help {
        println!("{}", options::HELP);
        return Ok(());
    }
    let binaries = match options.binaries {
        Some(path) => path,
        None => backend::binaries()?,
    };
    let data = options.data.unwrap_or_else(|| binaries.join("machines"));

    if let Some(id) = options.guest_ping {
        agent(binaries, &data, id)?.ping()?;
        println!("OK");
        return Ok(());
    }
    if let Some((id, program, arguments)) = options.guest_exec {
        let result = agent(binaries, &data, id)?.exec(&program, &arguments)?;
        std::io::stdout().write_all(&result.stdout)?;
        std::io::stderr().write_all(&result.stderr)?;
        std::process::exit(result.exit_code);
    }
    if options.agent {
        return worker::agent(data, binaries);
    }
    i18n::load();
    shortcut::load();
    start::run(start::Launch {
        data,
        binaries,
        accelerated: !options.compatibility,
        machine: options.start,
        screenshot: options.screenshot,
        smoke_sharing: options.smoke_sharing,
    })
    .map_err(|error| anyhow::anyhow!("{error}"))
}

/// Set a 14-char Linux comm name (`qemu-lightning`) so `ps`, `killall`, and `pkill` never see a
/// truncated `qemu-lightning-` (Linux caps `TASK_COMM_LEN` at 15 chars + NUL), and raise soft
/// `RLIMIT_NOFILE` from desktop launchers' 1024 default so QEMU (9pfs + 1024 Venus mappings) and
/// `lightning-venus-host` (4096 blobs + 1024 mappings) never hit `EMFILE`.
#[cfg(target_os = "linux")]
fn init_linux_process() {
    unsafe {
        libc::prctl(libc::PR_SET_NAME, c"qemu-lightning".as_ptr(), 0, 0, 0);
        let mut rlim = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut rlim) == 0 {
            let target = rlim.rlim_max.min(524_288).max(rlim.rlim_cur);
            if target > rlim.rlim_cur {
                rlim.rlim_cur = target;
                let _ = libc::setrlimit(libc::RLIMIT_NOFILE, &rlim);
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn init_linux_process() {}

fn main() {
    init_linux_process();
    if let Err(error) = run() {
        eprintln!("Qemu: {error:#}");
        std::process::exit(1);
    }
}
