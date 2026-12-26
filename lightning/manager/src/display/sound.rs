//! Module: lightning.manager.display.sound
//! Purpose: Play the sound that QEMU sends through a VNC connection.
//! Created: 2026-12-25
//! Architecture: One thread feeds one long-running system player, the same players HexTk uses.
//! Without a player the samples are dropped and the display keeps working.
use std::{
    fs::File,
    io::{self, Write},
    os::fd::{AsRawFd, OwnedFd},
    process::{Child, Command, Stdio},
    sync::mpsc,
};

pub const RATE: u32 = 48_000;
pub const CHANNELS: u8 = 2;
const FRAME_BYTES: usize = 4;
const BYTES_PER_SECOND: usize = RATE as usize * FRAME_BYTES;
/// Enough queued sound to survive a busy moment, little enough to stay in step.
const MAX_WAITING: usize = BYTES_PER_SECOND / 4;
/// The system's default pipe alone would add a third of a second of delay.
const PIPE_BYTES: libc::c_int = 16 * 1024;

/// PulseAudio's and ALSA's players; PipeWire serves both.
const PLAYERS: [(&str, &[&str]); 2] = [
    (
        "paplay",
        &[
            "--raw",
            "--format=s16le",
            "--rate=48000",
            "--channels=2",
            "--client-name=Qemu Lightning",
        ],
    ),
    (
        "aplay",
        &["-q", "-t", "raw", "-f", "S16_LE", "-r", "48000", "-c", "2"],
    ),
];

pub struct Speaker(mpsc::Sender<Vec<u8>>);

impl Speaker {
    pub fn open(latency_ms: u32) -> Self {
        let (samples, inbox) = mpsc::channel();
        let started = std::thread::Builder::new()
            .name("vm-sound".into())
            .spawn(move || {
                if let Err(error) = run(&inbox, latency_ms) {
                    eprintln!("Qemu sound: {error}");
                }
            });

        if let Err(error) = started {
            eprintln!("Qemu sound: {error}");
        }
        Self(samples)
    }

    pub fn play(&self, samples: Vec<u8>) {
        // A stopped speaker means there is no player; that was reported once.
        let _ = self.0.send(samples);
    }
}

/// A nested Wayland session can expose just the Pulse socket. The ALSA
/// default may be a PipeWire device with no native PipeWire socket in it.
pub(crate) fn pulse_pcm_available() -> bool {
    use std::path::Path;
    Path::new("/etc/alsa/conf.d/50-pulseaudio.conf").is_file()
        && (std::env::var_os("PULSE_SERVER").is_some()
            || std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|root| {
                let root = Path::new(&root);
                root.join("pulse/native").exists() && !root.join("pipewire-0").exists()
            }))
}

fn player(latency_ms: u32) -> io::Result<Child> {
    for (program, arguments) in PLAYERS {
        let mut command = Command::new(program);
        command.args(arguments);
        if program == "paplay" {
            command.arg(format!("--latency-msec={latency_ms}"));
        } else {
            if pulse_pcm_available() {
                command.args(["-D", "pulse"]);
            }
            command.arg("-B").arg((latency_ms * 1000).to_string());
        }
        let started = command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();

        match started {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            other => return other,
        }
    }
    Err(io::Error::other(
        "Install pulseaudio-utils or alsa-utils to hear the guest",
    ))
}

fn run(inbox: &mpsc::Receiver<Vec<u8>>, latency_ms: u32) -> io::Result<()> {
    let mut player = player(latency_ms)?;
    let input = player.stdin.take().map(OwnedFd::from).map(File::from);
    let played = match input {
        Some(input) => feed(inbox, input),
        None => Ok(()),
    };
    // The closed pipe ends the player, so it never outlives the display.
    let _ = player.wait();
    played
}

/// Writing waits for the player, which sets the pace.
fn feed(inbox: &mpsc::Receiver<Vec<u8>>, mut input: File) -> io::Result<()> {
    // SAFETY: the descriptor is open; a refusal only leaves the default size.
    unsafe { libc::fcntl(input.as_raw_fd(), libc::F_SETPIPE_SZ, PIPE_BYTES) };

    while let Ok(mut waiting) = inbox.recv() {
        waiting.extend(inbox.try_iter().flatten());
        input.write_all(newest(&waiting, MAX_WAITING))?;
    }
    Ok(())
}

/// Drop the oldest whole frames rather than drift behind the picture.
pub fn newest(samples: &[u8], limit: usize) -> &[u8] {
    let extra = samples.len().saturating_sub(limit);
    &samples[extra.next_multiple_of(FRAME_BYTES).min(samples.len())..]
}
