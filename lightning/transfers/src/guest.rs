//! Module: lightning.transfers.guest
//! Purpose: Synchronize transfers and clipboard events in the signed-in Windows session.
//! Created: 2026-10-08
//! Architecture: User-mode Rust helper, no kernel driver or elevation required.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
#[cfg(any(windows, test))]
mod app_capture;
#[cfg(windows)]
mod apps_guest;
#[cfg(windows)]
use lightning_protocol::apps_wire;
mod bulk_cli;
#[cfg(any(windows, test))]
mod download;
#[cfg(any(windows, test))]
mod range;
#[cfg(windows)]
mod capture_worker;
#[cfg(windows)]
mod clipboard_guest;
#[cfg(any(windows, test))]
mod desktop_drop;
#[cfg(windows)]
use lightning_protocol::html as clipboard_html;
#[cfg(windows)]
mod clipboard_image;
#[cfg(windows)]
mod ole_drag;
mod win32;
use lightning_protocol::wire;
#[cfg(windows)]
use std::thread;
use std::{
    fs::{self, File},
    io::{self},
    net::TcpStream,
    path::{Path, PathBuf},
    time::Duration,
};

#[cfg(windows)]
const POLL_SECONDS: u64 = 2;

#[derive(Clone)]
struct Client {
    address: String,
    token: String,
    downloads: PathBuf,
    receive_lock: std::sync::Arc<std::sync::Mutex<()>>,
}
impl Client {
    fn connect(&self, operation: u8) -> io::Result<TcpStream> {
        self.connect_with_timeout(operation, Duration::from_secs(wire::IO_SECONDS))
    }

    fn connect_with_timeout(&self, operation: u8, timeout: Duration) -> io::Result<TcpStream> {
        let endpoint = self
            .address
            .parse()
            .map_err(|_| wire::fail("Invalid numeric transfer endpoint"))?;
        let mut stream = TcpStream::connect_timeout(&endpoint, timeout)?;
        let timeout = if matches!(operation, wire::GET_TREE_RANGE | wire::GET_TREE |
            wire::CLIPBOARD_GET_BATCH | wire::DRAG_EXPORT_TREE | wire::CLIPBOARD_PUT_FILES) {
            Duration::from_secs(wire::BULK_IDLE_SECONDS)
        } else { timeout };
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        wire::authenticate(&mut stream, &self.token, operation)?;
        Ok(stream)
    }
    fn receive(&self) -> io::Result<usize> {
        #[cfg(windows)]
        let _bridge_receiver = win32::process::receive_guard(&self.address)?;
        let _receive = self
            .receive_lock
            .lock()
            .map_err(|_| wire::fail("Download worker unavailable"))?;
        let mut stream = self.connect(wire::LIST)?;
        wire::check_status(&mut stream)?;
        let count = wire::u64_read(&mut stream)?;

        if count > wire::MAX_QUEUE_FILES {
            return Err(wire::fail("Host queue exceeds limit"));
        }
        let mut pending = Vec::new();

        for _ in 0..count {
            pending.push((
                wire::text_read(&mut stream)?,
                wire::text_read(&mut stream)?,
                wire::u64_read(&mut stream)?,
            ));
        }
        for (id, name, size) in &pending {
            wire::filename(name)?;
            if !wire::valid_token_id(id) {
                return Err(wire::fail("Invalid file identity"));
            }
            let directory = self.downloads.join(id);
            fs::create_dir_all(&directory)?;
            let destination = directory.join(name);

            if !destination.exists() {
                let mut stream = self.connect(wire::GET)?;
                wire::text_write(&mut stream, id)?;
                wire::check_status(&mut stream)?;
                let declared = wire::u64_read(&mut stream)?;

                if declared != *size {
                    return Err(wire::fail("File size changed during transfer"));
                }
                let temporary = directory.join(".partial");
                let mut file = File::create(&temporary)?;
                wire::receive_file(&mut stream, &mut file, *size)?;
                file.sync_all()?;
                drop(file);
                fs::rename(temporary, destination)?;
            } else if fs::metadata(destination)?.len() != *size {
                return Err(wire::fail("Existing download has unexpected size"));
            }
            let mut stream = self.connect(wire::ACK)?;
            wire::text_write(&mut stream, id)?;
            wire::check_status(&mut stream)?;
        }
        Ok(pending.len())
    }
    #[cfg(windows)]
    fn receive_drop(&self, ids: &[String], place: impl Fn(usize) -> io::Result<()>) -> io::Result<()> {
        let _bridge_receiver = win32::process::receive_guard(&self.address)?;
        let receive = self
            .receive_lock
            .lock()
            .map_err(|_| wire::fail("Download worker unavailable"))?;
        for (index, id) in ids.iter().enumerate() {
            if !wire::valid_token_id(id) {
                return Err(wire::fail("Invalid file identity"));
            }
            let destination = self.downloads.join(id);
            if !destination.exists() {
                let mut reader = match range::TreeReader::open(self, id)? {
                    Some(reader) => reader,
                    None => {
                        drop(receive);
                        self.receive()?;
                        return ids.iter().enumerate().try_for_each(|(index, _)| place(index));
                    }
                };
                let staging = self.downloads.join(format!(".partial-{id}"));
                let _ = fs::remove_dir_all(&staging);
                let result = (|| {
                    fs::create_dir_all(&staging)?;
                    reader.extract(&staging)?;
                    fs::rename(&staging, &destination)?;
                    place(index)
                })();
                reader.finish(result.is_ok());
                if let Err(error) = result {
                    let _ = fs::remove_dir_all(&staging);
                    return Err(error);
                }
            } else {
                place(index)?;
            }
            let mut ack = self.connect(wire::ACK)?;
            wire::text_write(&mut ack, id)?;
            wire::check_status(&mut ack)?;
        }
        Ok(())
    }
    fn send_bytes(&self, path: &Path) -> io::Result<u64> {
        let name = path
            .file_name()
            .and_then(|p| p.to_str())
            .ok_or_else(|| wire::fail("Filename must be Unicode"))?;
        wire::filename(name)?;
        let mut file = File::open(path)?;
        let metadata = file.metadata()?;

        if !metadata.is_file() || metadata.len() > wire::MAX_FILE_BYTES {
            return Err(wire::fail(
                "Send regular files up to 8 GiB; archive folders first",
            ));
        }
        let mut stream = self.connect(wire::PUT)?;
        wire::text_write(&mut stream, name)?;
        wire::u64_write(&mut stream, metadata.len())?;
        wire::receive_file(&mut file, &mut stream, metadata.len())?;
        wire::check_status(&mut stream)?;
        Ok(metadata.len())
    }
}

fn configured_client(configuration: &Path, downloads: PathBuf) -> io::Result<Client> {
    const MAX_CONFIGURATION_BYTES: u64 = 4096;
    let file = File::open(configuration)?;

    if !file.metadata()?.is_file() || file.metadata()?.len() > MAX_CONFIGURATION_BYTES {
        return Err(wire::fail("Invalid transfer configuration file"));
    }
    let mut config = String::new();
    std::io::Read::read_to_string(
        &mut std::io::Read::take(file, MAX_CONFIGURATION_BYTES + 1),
        &mut config,
    )?;

    if config.len() as u64 > MAX_CONFIGURATION_BYTES {
        return Err(wire::fail("Transfer configuration exceeds its limit"));
    }
    let mut lines = config.lines();
    let address = lines
        .next()
        .ok_or_else(|| wire::fail("Missing host address"))?
        .to_owned();
    let token = lines
        .next()
        .ok_or_else(|| wire::fail("Missing host token"))?
        .to_owned();

    let endpoint: std::net::SocketAddr = address
        .parse()
        .map_err(|_| wire::fail("Transfer address must be numeric with a port"))?;

    if endpoint.port() == 0 || !wire::valid_token_id(&token) || lines.any(|line| !line.is_empty()) {
        return Err(wire::fail("Invalid host transfer configuration"));
    }
    fs::create_dir_all(&downloads)?;
    Ok(Client {
        address,
        token,
        downloads,
        receive_lock: Default::default(),
    })
}

#[cfg(windows)]
fn client() -> io::Result<Client> {
    let executable = std::env::current_exe()?;
    let configuration = executable
        .parent()
        .ok_or_else(|| wire::fail("Missing helper directory"))?
        .join("transfer.conf");
    let profile = std::env::var_os("USERPROFILE")
        .ok_or_else(|| wire::fail("Missing Windows profile directory"))?;
    configured_client(
        &configuration,
        PathBuf::from(profile).join("Downloads/Qemu"),
    )
}

#[cfg(windows)]
mod window {
    use super::win32::{window as w32, Hwnd};
    use super::*;
    use std::sync::atomic::Ordering;

    pub(super) const WM_CLIPBOARD_OP: u32 = 0x8001;
    pub(super) const WM_DRAG_STATE: u32 = 0x8002;
    const TIMER_ID: usize = 1;
    const TIMER_MS: u32 = 50;

    struct State {
        clipboard: super::clipboard_guest::Sync,
        drag: super::ole_drag::Desktop,
        progress: Option<(w32::OwnedWindow, String)>,
        sharing: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    // Use a native, non-activating status line. It never owns the clipboard
    // or intercepts clicks intended for Explorer.
    fn show_progress(slot: &mut Option<(w32::OwnedWindow, String)>) {
        let Some(caption) = lightning_protocol::progress::current() else {
            *slot = None;
            return;
        };
        if let Some((window, previous)) = slot {
            if *previous != caption {
                w32::set_window_text(window.hwnd(), &caption);
                *previous = caption;
            }
            return;
        }
        const SS_CENTER: u32 = 1;
        const SS_CENTERIMAGE: u32 = 0x200;
        const WS_EX_TRANSPARENT: u32 = 0x20;
        let width = 230;
        let x = (w32::system_metrics(w32::SM_CXSCREEN) - width - 16).max(0);
        if let Ok(window) = w32::OwnedWindow::create_popup(
            w32::WS_EX_NOACTIVATE | w32::WS_EX_TOOLWINDOW | w32::WS_EX_TOPMOST
                | w32::WS_EX_LAYERED | WS_EX_TRANSPARENT,
            "STATIC", &caption, w32::WS_POPUP | SS_CENTER | SS_CENTERIMAGE,
            x, 16, width, 34,
        ) {
            w32::set_layered_alpha(window.hwnd(), 235);
            w32::show_window(window.hwnd(), w32::SW_SHOWNOACTIVATE);
            *slot = Some((window, caption));
        }
    }

    impl w32::WindowHandler for State {
        fn on_clipboard_update(&mut self) {
            self.clipboard.notify_change();
        }

        fn on_timer(&mut self, _timer_id: usize) {
            self.drag.tick();
            show_progress(&mut self.progress);
        }

        fn on_custom_message(
            &mut self,
            window: Hwnd,
            message: u32,
            _wparam: usize,
            _lparam: isize,
        ) -> bool {
            if message == WM_DRAG_STATE {
                // The message only wakes the STA. All state comes from the
                // authenticated worker queue, never from message parameters.
                self.on_timer(TIMER_ID);
                true
            } else if message == WM_CLIPBOARD_OP {
                self.clipboard.handle_message(window);
                true
            } else {
                false
            }
        }

        fn on_destroy(&mut self, window: Hwnd) {
            w32::remove_clipboard_format_listener(window);
            self.sharing.store(false, Ordering::Release);
            super::apps_guest::release_input();
        }
    }

    // Keep a nonvisual top-level HWND for clipboard ownership, notifications
    // and setup's existing FindWindow / WM_CLOSE update handshake. A message-
    // only HWND would break upgrades from older installers.
    fn event_target() -> io::Result<Hwnd> {
        const CLASS: &str = "QemuTransferWindow";
        w32::register_class::<State>(CLASS, false)?;
        w32::create_window(
            w32::WS_EX_TOOLWINDOW | w32::WS_EX_NOACTIVATE,
            CLASS,
            "",
            w32::WS_POPUP,
            0,
            0,
            0,
            0,
            Hwnd::NULL,
            0,
        )
    }

    pub fn run(client: Client) -> io::Result<()> {
        w32::set_thread_dpi_aware_per_monitor_v2();
        let hwnd = event_target()?;
        let drag = super::ole_drag::Desktop::open(client.clone(), hwnd)?;
        let sharing = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        super::apps_guest::start(client.clone(), sharing.clone());
        let state = Box::new(State {
            clipboard: super::clipboard_guest::Sync::start(client.clone(), hwnd),
            drag,
            progress: None,
            sharing,
        });
        w32::attach_handler(hwnd, state);
        w32::add_clipboard_format_listener(hwnd)?;
        w32::set_timer(hwnd, TIMER_ID, TIMER_MS)?;
        thread::spawn(move || {
            let mut last_error = None;
            loop {
                let error = client.receive().err().map(|e| e.kind());
                if error != last_error {
                    if let Some(kind) = error {
                        super::ole_drag::log_drag(&format!("receive failed: {kind:?}"));
                    }
                    last_error = error;
                }
                thread::sleep(Duration::from_secs(POLL_SECONDS));
            }
        });
        // Setup checks the owning PID and this readiness marker before cleanup.
        w32::set_window_text(hwnd, "QemuTransfersReady");
        w32::run_message_loop();
        Ok(())
    }

    #[test]
    fn event_target_is_invisible_but_discoverable_by_setup() {
        let hwnd = event_target().unwrap();
        assert!(!w32::is_window_visible(hwnd));
        assert!(w32::window_text(hwnd).unwrap_or_default().is_empty());
        assert_eq!(w32::find_window("QemuTransferWindow"), Some(hwnd));
        w32::post_message(hwnd, w32::WM_CLOSE, 0, 0).unwrap();
        w32::run_message_loop();
    }
}

fn main() {
    // Bulk commands bypass the window and never require synthetic guest input.
    if let Some(code) = bulk_cli::dispatch(std::env::args_os().skip(1)) {
        std::process::exit(code);
    }
    #[cfg(windows)]
    if std::env::args().nth(1).as_deref() == Some(capture_worker::WORKER_ARGUMENT) {
        if apps_guest::capture_worker().is_err() {
            std::process::exit(1);
        }
        return;
    }
    #[cfg(windows)]
    if let Err(error) =
        win32::process::instance().and_then(|_instance| client().and_then(window::run))
    {
        ole_drag::log_drag(&format!("transfer startup failed: {:?}", error.kind()));
        std::process::exit(1);
    }
    #[cfg(not(windows))]
    {
        eprintln!("This helper runs in the Windows guest.");
    }
}

#[cfg(all(windows, test))]
#[path = "native_tests.rs"]
mod native_capture_tests;
