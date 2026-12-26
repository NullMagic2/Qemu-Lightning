//! Module: lightning.manager.options
//! Purpose: Read the command line of the manager.
//! Created: 2026-12-25
//! Architecture: Plain data without a toolkit, so headless modes never open a display.
use anyhow::{bail, ensure, Context, Result};
use std::path::PathBuf;
use uuid::Uuid;

pub const HELP: &str = "Qemu
  --data-dir PATH     VM library (default: Binaries/machines)
  --binaries PATH     Published QEMU build directory
  --agent             Headless JSON management protocol for SSH
  --start UUID        Start an existing VM after the GUI connects
  --embedded-display  Use the compatibility display instead of the accelerated one
  --guest-ping UUID   Check QEMU Guest Agent connectivity for a running VM
  --guest-exec UUID PATH [-- ARGS...]  Run a command via QEMU Guest Agent
  --smoke-sharing      Exercise native shared windows with a test pattern and no VM
  --smoke-screenshot PATH  Draw the real window, save PNG, then exit";

#[derive(Debug, Default, PartialEq)]
pub struct Options {
    pub data: Option<PathBuf>,
    pub binaries: Option<PathBuf>,
    pub agent: bool,
    pub compatibility: bool,
    pub start: Option<Uuid>,
    pub guest_ping: Option<Uuid>,
    pub guest_exec: Option<(Uuid, String, Vec<String>)>,
    pub smoke_sharing: bool,
    pub screenshot: Option<PathBuf>,
    pub help: bool,
}

impl Options {
    pub fn parse(arguments: impl IntoIterator<Item = String>) -> Result<Self> {
        let mut arguments = arguments.into_iter();
        let mut options = Self::default();

        while let Some(name) = arguments.next() {
            let mut value = || {
                arguments
                    .next()
                    .with_context(|| format!("{name} needs a value"))
            };
            let machine = |text: String| {
                Uuid::parse_str(&text).with_context(|| format!("{name} needs a VM UUID"))
            };
            match name.as_str() {
                "--data-dir" => options.data = Some(value()?.into()),
                "--binaries" => options.binaries = Some(value()?.into()),
                "--agent" => options.agent = true,
                "--embedded-display" => options.compatibility = true,
                "--start" => options.start = Some(machine(value()?)?),
                "--guest-ping" => options.guest_ping = Some(machine(value()?)?),
                "--guest-exec" => {
                    let id = machine(value()?)?;
                    let program = value()?;
                    // Everything after the program belongs to the guest's command.
                    let mut rest: Vec<String> = arguments.collect();

                    if rest.first().is_some_and(|first| first == "--") {
                        rest.remove(0);
                    }
                    options.guest_exec = Some((id, program, rest));
                    break;
                }
                "--smoke-sharing" => options.smoke_sharing = true,
                "--smoke-screenshot" => options.screenshot = Some(value()?.into()),
                "--help" => options.help = true,
                _ => bail!("Unknown option: {name}"),
            }
        }
        ensure!(
            !(options.agent && options.start.is_some()),
            "--start requires the GUI; use the agent Action protocol instead"
        );
        ensure!(
            !options.smoke_sharing
                || (!options.agent
                    && options.guest_exec.is_none()
                    && options.guest_ping.is_none()
                    && options.start.is_none()
                    && options.screenshot.is_none()),
            "--smoke-sharing runs alone"
        );
        Ok(options)
    }
}
