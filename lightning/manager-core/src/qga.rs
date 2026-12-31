//! Module: lightning.manager.qga
//! Purpose: Speak the QEMU Guest Agent (org.qemu.guest_agent.0) JSON protocol over a private Unix socket.
//! Created: 2026-11-30
//! Architecture: Bounded Unix-socket I/O with guest-sync-delimited framing and base64 encoding.
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const IO_TIMEOUT: Duration = Duration::from_secs(5);
const EXEC_TIMEOUT: Duration = Duration::from_secs(120);
const POLL_INTERVAL: Duration = Duration::from_millis(100);
const MAX_MESSAGE_BYTES: u64 = 16 * 1024 * 1024;
const SENTINEL: u8 = 0xff;

// Idempotent, session-only setup. Do not cover an existing guest directory,
// change boot configuration, or remount a tag the user mounted elsewhere.
fn linux_mount_script(protocol: crate::model::ShareProtocol) -> Result<String> {
    use crate::model::ShareProtocol::*;
    let (kind, source, action) = match protocol {
        NineP => (
            "9p",
            "shared",
            "exec mount -t 9p -o trans=virtio,version=9p2000.L,nodev,nosuid shared \"$dir\"",
        ),
        VirtioFs => (
            "virtiofs",
            "shared",
            "exec mount -t virtiofs -o nodev,nosuid shared \"$dir\"",
        ),
        PrivateSmb => (
            "cifs",
            "//10.0.2.2/shared",
            r#"read -r user
read -r PASSWD
export PASSWD
exec mount -t cifs -o "username=$user,nodev,nosuid" //10.0.2.2/shared "$dir""#,
        ),
        WebDav => (
            "davfs",
            "http://10.0.2.2:8080/*",
            r#"read -r token
exec mount -t davfs -o nodev,nosuid "http://10.0.2.2:8080/$token/" "$dir" </dev/null"#,
        ),
        Automatic => bail!("Unresolved sharing protocol"),
    };
    Ok(format!(
        r#"set -eu
[ "$(uname -s)" = Linux ]
if findmnt -rn -t {kind} -S '{source}' >/dev/null; then exit 0; fi
dir=/mnt/qemu-lightning
[ ! -L "$dir" ]
mkdir -p "$dir"
[ "$(readlink -f "$dir")" = "$dir" ]
! mountpoint -q "$dir" || exit 1
[ -z "$(ls -A "$dir")" ]
{action}
"#
    ))
}

#[derive(Debug, PartialEq, Eq)]
pub struct ExecResult {
    pub exit_code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub out_truncated: bool,
    pub err_truncated: bool,
}

pub struct Qga {
    stream: BufReader<UnixStream>,
}

impl Qga {
    pub fn connect(path: &Path) -> Result<Self> {
        Self::connect_with_timeout(path, IO_TIMEOUT)
    }

    pub fn connect_with_timeout(path: &Path, timeout: Duration) -> Result<Self> {
        let stream = crate::control_socket::connect(path, timeout).with_context(|| {
            format!(
                "Could not connect to the QEMU Guest Agent socket at {}",
                path.display()
            )
        })?;
        let mut qga = Self {
            stream: BufReader::new(stream),
        };
        qga.sync(timeout)?;
        Ok(qga)
    }

    fn sync(&mut self, timeout: Duration) -> Result<()> {
        let token = (SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_nanos()
            & 0x7fff_ffff)
            .max(1) as u64;
        let payload = format!(
            "{}\n",
            json!({"execute": "guest-sync-delimited", "arguments": {"id": token}})
        );
        {
            let writer = self.stream.get_mut();
            writer.write_all(&[SENTINEL])?;
            writer.write_all(payload.as_bytes())?;
            writer.flush()?;
        }
        // Discard any buffered stale bytes until the agent echoes the 0xFF sentinel.
        let mut byte = [0u8; 1];
        let mut discarded = 0u64;
        loop {
            let n = self.stream.read(&mut byte)?;
            ensure!(n == 1, "QEMU Guest Agent disconnected during sync");
            if byte[0] == SENTINEL {
                break;
            }
            discarded += 1;
            ensure!(
                discarded <= MAX_MESSAGE_BYTES,
                "QEMU Guest Agent sent excessive pre-sync data"
            );
        }
        let start = Instant::now();
        while start.elapsed() < timeout {
            let Ok(reply) = self.read_json() else {
                continue;
            };
            if reply.get("return").and_then(Value::as_u64) == Some(token) {
                return Ok(());
            }
        }
        bail!("Timed out waiting for QEMU Guest Agent sync reply")
    }

    fn read_json(&mut self) -> Result<Value> {
        let mut raw = Vec::new();
        let size = self
            .stream
            .by_ref()
            .take(MAX_MESSAGE_BYTES)
            .read_until(b'\n', &mut raw)?;
        ensure!(
            size > 0 && raw.ends_with(b"\n"),
            "QEMU Guest Agent disconnected or exceeded the message limit"
        );
        // Subsequent delimited sync replies queued from earlier boot-time polls
        // each begin with a raw 0xFF sentinel byte (not valid UTF-8); take the
        // JSON frame following the last sentinel on this line.
        let slice = match raw.iter().rposition(|&b| b == SENTINEL) {
            Some(idx) => &raw[idx + 1..],
            None => &raw[..],
        };
        Ok(serde_json::from_slice(slice)?)
    }

    pub fn execute(&mut self, command: &str, arguments: Option<Value>) -> Result<Value> {
        let request = match arguments {
            Some(args) => json!({"execute": command, "arguments": args}),
            None => json!({"execute": command}),
        };
        writeln!(self.stream.get_mut(), "{request}")?;
        self.stream.get_mut().flush()?;
        let response = self.read_json()?;
        if let Some(error) = response.get("error") {
            bail!(
                "QEMU Guest Agent: {}",
                error["desc"].as_str().unwrap_or("unknown error")
            );
        }
        response
            .get("return")
            .cloned()
            .context("QEMU Guest Agent reply has no return field")
    }

    /// Guest scripts receive only the fixed export tag or a per-boot login on
    /// stdin. No USB names, host paths or passwords in command lines.
    pub(crate) fn mount_usb_share(&mut self, share: &crate::runtime::sharing::GuestShare) -> Result<bool> {
        use crate::model::ShareProtocol::*;
        let os = self.execute("guest-get-osinfo", None)?;
        let windows = os["id"] == "mswindows";
        let result = if windows {
            let script = match share.protocol {
                PrivateSmb => r#"
$ErrorActionPreference = 'Stop'
$path = '\\10.0.2.2\shared'
if (Get-SmbGlobalMapping | Where-Object RemotePath -eq $path) { exit 0 }
$user = [Console]::ReadLine()
$pass = ConvertTo-SecureString ([Console]::ReadLine()) -AsPlainText -Force
$cred = [pscredential]::new($user, $pass)
$letter = 90..68 | ForEach-Object { ([char]$_).ToString() + ':' } | Where-Object { -not (Test-Path "$_\") } | Select-Object -First 1
if (!$letter) { exit 1 }
New-SmbGlobalMapping -RemotePath $path -LocalPath $letter -Credential $cred -Persistent $false
"#,
                VirtioFs => "$ErrorActionPreference = 'Stop'; Start-Service VirtioFsSvc",
                WebDav => r#"
$ErrorActionPreference = 'Stop'
$token = [Console]::ReadLine()
if ($token -notmatch '^[0-9a-f]{32}$') { exit 1 }
Start-Service WebClient
$path = "\\10.0.2.2@8080\DavWWWRoot\$token"
$desktop = [Environment]::GetFolderPath('CommonDesktopDirectory')
$file = Join-Path $desktop 'Qemu Lightning USB.lnk'
$link = (New-Object -ComObject WScript.Shell).CreateShortcut($file)
if ((Test-Path $file) -and $link.Description -ne 'Qemu Lightning WebDAV') { exit 1 }
$link.Description = 'Qemu Lightning WebDAV'
$link.TargetPath = $path
$link.Save()
"#,
                _ => return Ok(false),
            };
            self.exec_with_input("powershell.exe", &["-NoProfile".into(), "-NonInteractive".into(),
                "-Command".into(), script.into()], Duration::from_secs(15), &share.connection)?
        } else {
            let script = linux_mount_script(share.protocol)?;
            self.exec_with_input("/bin/sh", &["-c".into(), script], Duration::from_secs(15), &share.connection)?
        };
        ensure!(result.exit_code == 0, "Guest could not mount {:?}", share.protocol);
        Ok(!windows)
    }

    pub fn ping(&mut self) -> Result<()> {
        self.execute("guest-ping", None)?;
        Ok(())
    }

    pub fn exec(&mut self, path: &str, args: &[String]) -> Result<ExecResult> {
        self.exec_with_timeout(path, args, EXEC_TIMEOUT)
    }

    pub fn exec_with_timeout(
        &mut self,
        path: &str,
        args: &[String],
        timeout: Duration,
    ) -> Result<ExecResult> {
        self.exec_with_input(path, args, timeout, "")
    }

    fn exec_with_input(&mut self, path: &str, args: &[String], timeout: Duration, input: &str) -> Result<ExecResult> {
        let mut arguments = json!({
            "path": path,
            "capture-output": true,
        });
        if !args.is_empty() {
            arguments["arg"] = json!(args);
        }
        if !input.is_empty() {
            arguments["input-data"] = json!(STANDARD.encode(input));
        }
        let started = self.execute("guest-exec", Some(arguments))?;
        let pid = started["pid"]
            .as_i64()
            .context("QEMU Guest Agent guest-exec returned no pid")?;
        let deadline = Instant::now() + timeout;
        loop {
            let status = self.execute("guest-exec-status", Some(json!({"pid": pid})))?;
            if status["exited"].as_bool() == Some(true) {
                let exit_code = status["exitcode"].as_i64().unwrap_or(0) as i32;
                let stdout = match status["out-data"].as_str() {
                    Some(encoded) => decode_base64(encoded)?,
                    None => Vec::new(),
                };
                let stderr = match status["err-data"].as_str() {
                    Some(encoded) => decode_base64(encoded)?,
                    None => Vec::new(),
                };
                return Ok(ExecResult {
                    exit_code,
                    stdout,
                    stderr,
                    out_truncated: status["out-truncated"].as_bool().unwrap_or(false),
                    err_truncated: status["err-truncated"].as_bool().unwrap_or(false),
                });
            }
            ensure!(
                Instant::now() < deadline,
                "Guest command timed out after {} seconds (pid {pid})",
                timeout.as_secs()
            );
            thread::sleep(POLL_INTERVAL);
        }
    }
}

fn decode_base64(input: &str) -> Result<Vec<u8>> {
    let bytes: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    STANDARD.decode(bytes).context("Invalid base64 from guest agent")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn usb_guest_mount_uses_fixed_tag_and_preserves_existing_data() {
        use std::{fs, os::unix::fs::PermissionsExt, process::Command};
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("guest");
        let mount = root.path().join("mount");
        // Intercept mount in this process only. No guest, host mounts or root required.
        fs::write(&mount, "#!/bin/sh\necho \"$@\"\n").unwrap();
        fs::set_permissions(&mount, fs::Permissions::from_mode(0o755)).unwrap();
        let script = linux_mount_script(crate::model::ShareProtocol::NineP).unwrap()
            .replace("/mnt/qemu-lightning", dir.to_str().unwrap())
            .replace("exec mount ", &format!("exec {} ", mount.display()))
            .replace("if findmnt ", "if fake_findmnt ");
        let run = |already: bool| Command::new("/bin/sh")
            .arg("-c")
            .arg(format!("fake_findmnt() {{ {already}; }}\n{script}"))
            .output().unwrap();
        let result = run(false);
        assert!(result.status.success(), "{:?}", result.stderr);
        assert_eq!(String::from_utf8(result.stdout).unwrap().trim(),
            format!("-t 9p -o trans=virtio,version=9p2000.L,nodev,nosuid shared {}", dir.display()));
        fs::write(dir.join("existing"), "keep").unwrap();
        let busy = run(false);
        assert!(!busy.status.success() && busy.stdout.is_empty());
        let already = run(true);
        assert!(already.status.success() && already.stdout.is_empty());
    }

    #[test]
    fn usb_guest_mount_scripts_use_only_the_requested_transport() {
        use crate::model::ShareProtocol::*;
        use std::process::{Command, Stdio};
        for (protocol, source) in [
            (VirtioFs, "-t virtiofs -o nodev,nosuid shared"),
            (PrivateSmb, "-t cifs -o username=guest,nodev,nosuid //10.0.2.2/shared"),
            (WebDav, "-t davfs -o nodev,nosuid http://10.0.2.2:8080/guest/"),
        ] {
            let root = tempfile::tempdir().unwrap();
            let script = linux_mount_script(protocol).unwrap()
                .replace("/mnt/qemu-lightning", root.path().to_str().unwrap())
                .replace("exec mount ", "echo ")
                .replace("if findmnt ", "if false ");
            let mut shell = Command::new("/bin/sh").args(["-c", &script])
                .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
            shell.stdin.take().unwrap().write_all(b"guest\nprivate-test\n").unwrap();
            let out = shell.wait_with_output().unwrap();
            assert!(out.status.success());
            let printed = String::from_utf8(out.stdout).unwrap();
            assert!(printed.starts_with(source), "{printed}");
            assert!(!printed.contains("private-test"));
        }
    }

    #[test]
    fn base64_decode_handles_padding_and_rejects_malformed() {
        assert_eq!(decode_base64("").unwrap(), b"");
        assert_eq!(decode_base64("Zg==").unwrap(), b"f");
        assert_eq!(decode_base64("Zm8=").unwrap(), b"fo");
        assert_eq!(decode_base64("Zm9v").unwrap(), b"foo");
        assert_eq!(decode_base64("SGVsbG8gd29ybGQK").unwrap(), b"Hello world\n");
        assert!(decode_base64("abc").is_err());
        assert!(decode_base64("====").is_err());
        assert!(decode_base64("Zm=v").is_err());
    }

    #[test]
    fn sync_ping_and_exec_capture_output_over_unix_socket() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("qga");
        let listener = UnixListener::bind(&path).unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut sentinel = [0u8; 1];
            reader.read_exact(&mut sentinel).unwrap();
            assert_eq!(sentinel[0], SENTINEL);

            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let sync_req: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(sync_req["execute"], "guest-sync-delimited");
            let id = sync_req["arguments"]["id"].as_u64().unwrap();
            // Emit stale garbage AND multiple earlier delimited sync replies (each prefixed
            // with raw 0xFF) to verify framing recovery when boot-time polls queue up.
            reader.get_mut().write_all(b"stale-bytes").unwrap();
            reader.get_mut().write_all(&[SENTINEL]).unwrap();
            writeln!(reader.get_mut(), "{}", json!({"return": 999991u64})).unwrap();
            reader.get_mut().write_all(&[SENTINEL]).unwrap();
            writeln!(reader.get_mut(), "{}", json!({"return": 999992u64})).unwrap();
            reader.get_mut().write_all(&[SENTINEL]).unwrap();
            writeln!(reader.get_mut(), "{}", json!({"return": id})).unwrap();

            let mut polls = 0;
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap() == 0 {
                    break;
                }
                let req: Value = serde_json::from_str(&line).unwrap();
                let reply = match req["execute"].as_str().unwrap() {
                    "guest-ping" => json!({"return": {}}),
                    "guest-exec" => {
                        assert_eq!(req["arguments"]["path"], "cmd.exe");
                        assert_eq!(req["arguments"]["arg"], json!(["/c", "echo", "hi"]));
                        json!({"return": {"pid": 77}})
                    }
                    "guest-exec-status" => {
                        assert_eq!(req["arguments"]["pid"], 77);
                        polls += 1;
                        if polls == 1 {
                            json!({"return": {"exited": false}})
                        } else {
                            json!({"return": {
                                "exited": true,
                                "exitcode": 0,
                                "out-data": "aGkNCg==",
                                "err-data": ""
                            }})
                        }
                    }
                    other => panic!("Unexpected QGA command: {other}"),
                };
                writeln!(reader.get_mut(), "{reply}").unwrap();
            }
        });

        let mut qga = Qga::connect(&path).unwrap();
        qga.ping().unwrap();
        let result = qga
            .exec("cmd.exe", &["/c".into(), "echo".into(), "hi".into()])
            .unwrap();
        assert_eq!(result.exit_code, 0);
        assert_eq!(result.stdout, b"hi\r\n");
        assert!(result.stderr.is_empty());
        drop(qga);
        server.join().unwrap();
    }
}
