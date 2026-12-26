//! Module: lightning.manager.qga
//! Purpose: Speak the QEMU Guest Agent (org.qemu.guest_agent.0) JSON protocol over a private Unix socket.
//! Created: 2026-11-30
//! Architecture: Bounded Unix-socket I/O with guest-sync-delimited framing and dependency-free base64 decoding.
use anyhow::{bail, ensure, Context, Result};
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
            let reply = self.read_json()?;
            if reply.get("return").and_then(Value::as_u64) == Some(token) {
                return Ok(());
            }
        }
        bail!("Timed out waiting for QEMU Guest Agent sync reply")
    }

    fn read_json(&mut self) -> Result<Value> {
        let mut line = String::new();
        let size = self
            .stream
            .by_ref()
            .take(MAX_MESSAGE_BYTES)
            .read_line(&mut line)?;
        ensure!(
            size > 0 && line.ends_with('\n'),
            "QEMU Guest Agent disconnected or exceeded the message limit"
        );
        Ok(serde_json::from_str(&line)?)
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
        let mut arguments = json!({
            "path": path,
            "capture-output": true,
        });
        if !args.is_empty() {
            arguments["arg"] = json!(args);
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
    ensure!(bytes.len() % 4 == 0, "Invalid base64 length from guest agent");
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for (index, chunk) in bytes.chunks_exact(4).enumerate() {
        let is_last = (index + 1) * 4 == bytes.len();
        let mut vals = [0u8; 4];
        let mut pad = 0usize;
        for (i, &b) in chunk.iter().enumerate() {
            if b == b'=' {
                ensure!(is_last && i >= 2, "Invalid base64 padding");
                pad += 1;
                vals[i] = 0;
            } else {
                ensure!(pad == 0, "Data after base64 padding");
                vals[i] = match b {
                    b'A'..=b'Z' => b - b'A',
                    b'a'..=b'z' => b - b'a' + 26,
                    b'0'..=b'9' => b - b'0' + 52,
                    b'+' => 62,
                    b'/' => 63,
                    _ => bail!("Invalid base64 character"),
                };
            }
        }
        out.push((vals[0] << 2) | (vals[1] >> 4));
        if pad < 2 {
            out.push((vals[1] << 4) | (vals[2] >> 2));
        }
        if pad == 0 {
            out.push((vals[2] << 6) | vals[3]);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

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
            // Emit stale garbage before sentinel to verify framing recovery.
            reader.get_mut().write_all(b"stale-bytes").unwrap();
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
