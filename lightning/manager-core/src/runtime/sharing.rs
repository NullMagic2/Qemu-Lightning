//! USB exports are scoped to one VM boot. Only the host running QEMU probes
//! helpers and opens the share. No host paths or credentials go in UI replies.
use super::*;
use crate::model::{
    ShareChoices, ShareOptions,
    ShareProtocol::{self, *},
};
use std::net::{TcpListener, TcpStream};

const VIRTIOFSD: &str = "/usr/libexec/virtiofsd";
const SMBD: &str = "/usr/sbin/smbd";
const RCLONE: &str = "/usr/bin/rclone";

fn executable(path: &str) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0)
}

fn protocols(windows: bool, virtio: bool, ninep: bool, smb: bool, dav: bool) -> Vec<ShareProtocol> {
    let order = if windows {
        [PrivateSmb, VirtioFs, WebDav, NineP]
    } else {
        [VirtioFs, NineP, PrivateSmb, WebDav]
    };
    order
        .into_iter()
        .filter(|p| match p {
            PrivateSmb => smb,
            VirtioFs => virtio,
            WebDav => dav,
            NineP => ninep && !windows,
            Automatic => false,
        })
        .collect()
}

impl Runtime {
    pub(crate) fn share_choices(&self, m: &Machine, running: bool) -> ShareChoices {
        let (virtio, ninep) = *self.fs_devices.get_or_init(|| {
            let Ok(output) = Command::new(self.binaries.join(QEMU))
                .args(["-device", "help"])
                .output()
            else {
                return (false, false);
            };
            let devices = String::from_utf8_lossy(&output.stdout);
            (
                devices.contains("\"vhost-user-fs-pci\""),
                devices.contains("\"virtio-9p-pci\""),
            )
        });
        let network = self.uses_network_backend(m) && m.network_connected;
        let available = protocols(
            m.windows_guest(),
            virtio && executable(VIRTIOFSD),
            ninep,
            network && executable(SMBD) && executable("/usr/bin/openssl"),
            network && executable(RCLONE),
        );
        let mut choices = ShareChoices {
            available,
            pending_start: false,
        };
        if running && m.shared_usb.is_some() {
            let desired = choices.resolve(m.share_options());
            choices.pending_start = self.share_identity(m).map_or(true, |id| {
                id.shared_folder != m.shared_folder
                    || !id.export.zip(desired).is_some_and(|(active, next)| {
                        active.protocol == next.protocol && active.read_only == next.read_only
                    })
            });
        }
        choices
    }

    pub(super) fn share_identity(&self, m: &Machine) -> Result<Identity> {
        let id: Identity = serde_json::from_slice(&fs::read(self.socket(m, "process.json"))?)?;
        ensure!(
            process_start(id.pid)?.as_ref() == Some(&id.start),
            "VM identity mismatch"
        );
        Ok(id)
    }

    pub(crate) fn guest_share(&self, m: &Machine) -> Result<Option<GuestShare>> {
        let id = self.share_identity(m)?;
        let Some(options) = id.export else {
            return Ok(None);
        };
        if id.shared_folder != m.shared_folder
            || m.shared_usb.is_none()
            || !m.share_options().auto_mount
        {
            return Ok(None);
        }
        let connection = if matches!(options.protocol, PrivateSmb | WebDav) {
            fs::read_to_string(self.socket(m, "share/connection"))?
        } else {
            String::new()
        };
        Ok(Some(GuestShare {
            protocol: options.protocol,
            connection,
            pid: id.pid,
            start: id.start,
        }))
    }
}

pub(crate) struct GuestShare {
    pub protocol: ShareProtocol,
    pub connection: String,
    pid: u32,
    start: String,
}
impl GuestShare {
    pub fn running(&self) -> bool {
        process_start(self.pid).ok().flatten().as_ref() == Some(&self.start)
    }
}

pub(super) fn add_export(
    args: &mut Vec<String>,
    options: ShareOptions,
    path: &Path,
    socket: &Path,
    memory: u32,
) -> Result<()> {
    match options.protocol {
        NineP => {
            args.extend([
                "-virtfs".into(),
                format!(
            "local,path={},mount_tag=shared,security_model=mapped-xattr,id=shared,readonly={}",
            option_path(path)?, if options.read_only { "on" } else { "off" }),
            ])
        }
        VirtioFs => {
            let i = args
                .iter()
                .position(|a| a == "-machine")
                .context("No machine")?
                + 1;
            args[i].push_str(",memory-backend=ql-ram");
            args.extend([
                "-object".into(),
                format!("memory-backend-memfd,id=ql-ram,size={memory}M,share=on"),
                "-chardev".into(),
                format!("socket,id=ql-fs,path={}", option_path(socket)?),
                "-device".into(),
                "vhost-user-fs-pci,chardev=ql-fs,tag=shared".into(),
            ]);
        }
        PrivateSmb | WebDav => {} // Routed by lightning-network.
        Automatic => bail!("Unresolved sharing protocol"),
    }
    Ok(())
}

pub(super) struct Server {
    child: Child,
    pub route: Option<String>,
    directory: tempfile::TempDir,
}

impl Drop for Server {
    fn drop(&mut self) {
        // The helper owns its own process group, including any SMB sessions.
        if matches!(self.child.try_wait(), Ok(None)) {
            unsafe {
                libc::kill(-(self.child.id() as i32), libc::SIGTERM);
            }
            let deadline = Instant::now() + WORKER_EXIT_TIMEOUT;
            while matches!(self.child.try_wait(), Ok(None)) && Instant::now() < deadline {
                thread::sleep(RETRY);
            }
            if matches!(self.child.try_wait(), Ok(None)) {
                unsafe {
                    libc::kill(-(self.child.id() as i32), libc::SIGKILL);
                }
            }
        }
        let _ = self.child.wait();
        let link = self.directory.path().parent().unwrap().join("share");
        if fs::read_link(&link).is_ok_and(|target| target == self.directory.path()) {
            let _ = fs::remove_file(link);
        }
    }
}

impl Server {
    pub fn start(dir: &Path, m: &Machine, export: Option<ShareOptions>) -> Result<Option<Self>> {
        let Some(options) = export else {
            return Ok(None);
        };
        if options.protocol == NineP {
            return Ok(None);
        }
        let path = m.shared_folder.as_deref().context("Missing USB share")?;
        let directory = tempfile::Builder::new().prefix("usb-").tempdir_in(dir)?;
        let root = directory.path();
        fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
        let socket = dir.join("virtiofs");
        let mut route = None;
        let mut addr = None;
        let mut command = if options.protocol == VirtioFs {
            let mut cmd = managed_command(Path::new(VIRTIOFSD));
            cmd.arg("--shared-dir")
                .arg(path)
                .arg("--socket-path")
                .arg(&socket);
            if options.read_only {
                cmd.arg("--readonly");
            }
            cmd
        } else {
            let listener = TcpListener::bind(("127.0.0.1", 0))?;
            let endpoint = listener.local_addr()?;
            let token = uuid::Uuid::new_v4().simple().to_string();
            let (port, cmd, login) = if options.protocol == PrivateSmb {
                let (cmd, user) = samba(root, path, endpoint.port(), options.read_only, &token)?;
                (445, cmd, format!("{user}\n{token}\n"))
            } else {
                let mut cmd = managed_command(Path::new(RCLONE));
                // A fresh unguessable path avoids sending a reusable account password
                // to the guest WebDAV client. Only this VM gets the loopback route.
                cmd.env_clear()
                    .env("HOME", root)
                    .args(["serve", "webdav"])
                    .arg(path)
                    .args(["--config", "/dev/null", "--addr", &endpoint.to_string()])
                    .env("RCLONE_BASEURL", &token);
                if options.read_only {
                    cmd.arg("--read-only");
                }
                (8080, cmd, format!("{token}\n"))
            };
            fs::write(root.join("connection"), login)?;
            fs::set_permissions(root.join("connection"), fs::Permissions::from_mode(0o600))?;
            route = Some(format!("tcp:{port}={endpoint}"));
            addr = Some(endpoint);
            cmd
        };
        let child = command
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("Could not launch USB sharing service")?;
        let mut server = Self {
            child,
            route,
            directory,
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = server.child.try_wait()? {
                bail!("USB sharing service exited: {status}");
            }
            let ready = match addr {
                Some(a) => TcpStream::connect_timeout(&a, Duration::from_millis(100)).is_ok(),
                None => socket.exists(),
            };
            if ready {
                break;
            }
            ensure!(
                Instant::now() < deadline,
                "USB sharing service did not start"
            );
            thread::sleep(RETRY);
        }
        if options.protocol == WebDav {
            // Do not publish the route if an incompatible helper ignored the
            // per-boot URL prefix.
            use std::io::{BufRead, BufReader};
            let mut stream = TcpStream::connect_timeout(&addr.unwrap(), Duration::from_secs(1))?;
            stream.set_read_timeout(Some(Duration::from_secs(1)))?;
            stream.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
            let mut status = String::new();
            BufReader::new(stream).read_line(&mut status)?;
            ensure!(
                status.split_whitespace().nth(1) == Some("404"),
                "Private WebDAV setup failed"
            );
        }
        std::os::unix::fs::symlink(server.directory.path(), dir.join("share"))?;
        Ok(Some(server))
    }
}

// Samba uses a private passdb and one random, boot-scoped password. Never
// change the system Samba configuration or reuse the user's host credentials.
fn samba(root: &Path, path: &Path, port: u16, ro: bool, token: &str) -> Result<(Command, String)> {
    let user = String::from_utf8(Command::new("/usr/bin/id").arg("-un").output()?.stdout)?
        .trim()
        .to_owned();
    ensure!(
        !user.is_empty()
            && user
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c)),
        "Invalid sharing account"
    );
    let mut digest = Command::new("/usr/bin/openssl")
        .args(["dgst", "-provider", "legacy", "-md4", "-binary"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    digest.stdin.take().unwrap().write_all(
        &token
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    )?;
    let out = digest.wait_with_output()?;
    ensure!(
        out.status.success() && out.stdout.len() == 16,
        "Could not provision SMB account"
    );
    let hash: String = out.stdout.iter().map(|b| format!("{b:02X}")).collect();
    let uid = unsafe { libc::geteuid() };
    fs::write(
        root.join("accounts"),
        format!(
            "{user}:{uid}:XXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX:{hash}:[U          ]:LCT-00000001:\n"
        ),
    )?;
    std::os::unix::fs::symlink(path, root.join("volume"))?;
    let dir = path_text(root)?;
    ensure!(
        !dir.contains(['\n', '\r', '%']),
        "Invalid runtime directory"
    );
    let read_only = if ro { "yes" } else { "no" };
    let config = root.join("smb.conf");
    fs::write(
        &config,
        format!(
            "[global]
interfaces = 127.0.0.1
bind interfaces only = yes
smb ports = {port}
server role = standalone server
server min protocol = SMB2
server signing = mandatory
passdb backend = smbpasswd:{dir}/accounts
private dir = {dir}
pid directory = {dir}
state directory = {dir}
cache directory = {dir}
lock directory = {dir}
ncalrpc dir = {dir}/rpc
log file = {dir}/log
load printers = no
disable spoolss = yes
usershare max shares = 0
[shared]
path = {dir}/volume
valid users = {user}
guest ok = no
wide links = no
read only = {read_only}
"
        ),
    )?;
    let mut cmd = managed_command(Path::new(SMBD));
    cmd.args(["--foreground", "--no-process-group", "--configfile"])
        .arg(config);
    Ok((cmd, user))
}

#[cfg(test)]
mod usb_sharing_tests {
    use super::*;
    #[test]
    fn automatic_respects_guest_and_missing_helpers() {
        assert_eq!(
            protocols(true, true, true, true, true),
            [PrivateSmb, VirtioFs, WebDav]
        );
        assert_eq!(protocols(true, true, true, false, false), [VirtioFs]);
        assert_eq!(
            protocols(false, true, true, false, false),
            [VirtioFs, NineP]
        );
        let c = ShareChoices {
            available: vec![NineP],
            ..Default::default()
        };
        let mut o = ShareOptions {
            read_only: true,
            ..Default::default()
        };
        assert_eq!(c.resolve(o).unwrap().protocol, NineP);
        assert!(c.resolve(o).unwrap().read_only);
        o.protocol = PrivateSmb;
        assert_eq!(c.resolve(o), None);
        assert!(ShareChoices::default()
            .resolve(Default::default())
            .is_none());
    }
    #[test]
    fn only_one_export_and_no_network_path_in_qemu() {
        for protocol in [NineP, VirtioFs, PrivateSmb, WebDav] {
            let mut args = vec!["-machine".into(), "q35".into()];
            add_export(
                &mut args,
                ShareOptions {
                    protocol,
                    read_only: true,
                    auto_mount: true,
                },
                Path::new("/media/a,b"),
                Path::new("/tmp/fs"),
                2048,
            )
            .unwrap();
            let cmd = args.join(" ");
            match protocol {
                NineP => {
                    assert!(cmd.contains("path=/media/a,,b,"));
                    assert!(cmd.ends_with("readonly=on"));
                }
                VirtioFs => {
                    assert!(cmd.contains("q35,memory-backend=ql-ram"));
                    assert!(cmd.contains("size=2048M,share=on"));
                    assert!(cmd.contains("vhost-user-fs-pci,chardev=ql-fs,tag=shared"));
                }
                _ => assert_eq!(cmd, "-machine q35"),
            }
        }
    }
    #[test]
    fn legacy_usb_settings_keep_9p_and_new_options_round_trip() {
        let mut m = Machine::new("Ubuntu".into());
        let json = serde_json::to_string(&m).unwrap();
        assert!(!json.contains("usb_share"));
        assert_eq!(
            serde_json::from_str::<Machine>(&json)
                .unwrap()
                .share_options()
                .protocol,
            NineP
        );
        m.usb_share = Some(ShareOptions {
            protocol: VirtioFs,
            read_only: true,
            auto_mount: false,
        });
        assert_eq!(
            serde_json::from_slice::<Machine>(&serde_json::to_vec(&m).unwrap())
                .unwrap()
                .usb_share,
            m.usb_share
        );
    }
}
