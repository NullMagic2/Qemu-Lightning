//! Module: lightning.manager.tests.options
//! Purpose: Check the command line.
//! Created: 2026-12-25
//! Architecture: Parses plain strings; nothing is started.
use crate::options::Options;
use std::path::PathBuf;

const ID: &str = "1f6eb97a-2221-58d8-bd02-c7188a1b366d";

fn parse(line: &str) -> anyhow::Result<Options> {
    Options::parse(line.split_whitespace().map(str::to_owned))
}

#[test]
fn window_options_are_read() {
    let options = parse(&format!(
        "--data-dir /vms --binaries /build --start {ID} --embedded-display"
    ))
    .unwrap();
    assert_eq!(options.data, Some(PathBuf::from("/vms")));
    assert_eq!(options.binaries, Some(PathBuf::from("/build")));
    assert_eq!(options.start.unwrap().to_string(), ID);
    assert!(options.compatibility && !options.agent);
}

#[test]
fn guest_commands_keep_their_own_options() {
    let options = parse(&format!("--guest-exec {ID} cmd.exe -- /c --help")).unwrap();
    let (_, program, arguments) = options.guest_exec.unwrap();
    assert_eq!(program, "cmd.exe");
    assert_eq!(arguments, ["/c", "--help"]);
    assert!(!options.help);
}

#[test]
fn mistakes_are_refused() {
    assert!(parse("--start").is_err());
    assert!(parse("--start not-a-uuid").is_err());
    assert!(parse("--unknown").is_err());
    assert!(parse(&format!("--agent --start {ID}")).is_err());
}
