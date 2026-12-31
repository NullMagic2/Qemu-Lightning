//! Module: lightning.transfers.ole_drag
//! Purpose: Continue file drags between the Windows desktop and the emulator boundary.
//! Created: 2026-10-09
//! Architecture: Edge targets and synthetic drags use separate STAs. Only paths cross threads.
use super::{
    win32::{
        com::{
            self, ComPtr, DataObjectRef, DragAction, DropSourceHandler, DropTargetHandler,
            OleInitGuard, DROPEFFECT_COPY,
        },
        shell_drop::{self, ShellDropDataObject},
        window::{self as w32, OwnedWindow, Point},
        Hwnd,
    },
    wire, Client,
};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const EDGE_PIXELS: i32 = 4;
const LAYERED_NOACTIVATE_TOPMOST: u32 =
    w32::WS_EX_NOACTIVATE | w32::WS_EX_LAYERED | w32::WS_EX_TOPMOST;
const LAYERED_TOOL_TOPMOST: u32 =
    w32::WS_EX_TOOLWINDOW | w32::WS_EX_LAYERED | w32::WS_EX_TOPMOST;
const DRAG_POLL_ACTIVE_MS: u64 = 50;
const DRAG_POLL_IDLE_MS: u64 = 200;
const EDGE_STALE_MS: u64 = 1000;
const MAX_DRAG_LOG_BYTES: u64 = 32 * 1024;

pub(super) fn log_drag(message: &str) {
    let Some(base) = std::env::var_os("LOCALAPPDATA") else {
        return;
    };
    let dir = PathBuf::from(base).join("Qemu");
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join("drag.log");
    let truncate = fs::metadata(&path).is_ok_and(|meta| meta.len() > MAX_DRAG_LOG_BYTES);
    let Ok(mut file) = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(truncate)
        .append(!truncate)
        .open(&path)
    else {
        return;
    };
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let _ = writeln!(file, "[{stamp}] {message}");
}

fn extract_paths(data: &DataObjectRef<'_>) -> io::Result<Vec<PathBuf>> {
    let medium = data.get_hdrop()?;
    let Some(hdrop) = medium.hdrop() else {
        return Err(wire::fail("Unsupported drag medium"));
    };
    let files = shell_drop::paths_from_drop(hdrop, wire::MAX_QUEUE_FILES as usize);
    if files.is_empty() {
        return Err(wire::fail("Unsupported dragged item"));
    }
    Ok(files)
}

struct Target {
    files: mpsc::Sender<Vec<PathBuf>>,
    offered: Arc<AtomicBool>,
    accepted: AtomicBool,
}

impl DropTargetHandler for Target {
    fn on_enter(&self, data: &DataObjectRef<'_>) -> bool {
        #[cfg(test)]
        println!("OLE entered target");
        self.accepted.store(false, Ordering::Release);
        match extract_paths(data) {
            Ok(files) => {
                self.accepted.store(true, Ordering::Release);
                if !self.offered.swap(true, Ordering::AcqRel) && self.files.send(files).is_err() {
                    return false;
                }
                true
            }
            Err(_) => false,
        }
    }

    fn is_accepted(&self) -> bool {
        self.accepted.load(Ordering::Acquire)
    }
}

struct Source {
    started: Instant,
    first_poll: AtomicBool,
}

impl DropSourceHandler for Source {
    fn query_continue(&self, escape_pressed: bool, key_state: u32) -> DragAction {
        if escape_pressed {
            return DragAction::Cancel;
        }
        if !self.first_poll.swap(true, Ordering::AcqRel) {
            return DragAction::Continue;
        }
        // Let OLE enter the target window and process DragEnter/DragOver before dropping.
        if self.started.elapsed() < Duration::from_millis(120) {
            return DragAction::Continue;
        }
        if key_state & 1 == 0 || self.started.elapsed() > Duration::from_millis(1200) {
            DragAction::Drop
        } else {
            DragAction::Continue
        }
    }
}

fn mouse(x: u64, y: u64, buttons: u32) {
    super::apps_guest::drag_pointer(x, y, buttons);
}

pub(super) struct Imports(mpsc::SyncSender<DropFiles>);

impl Imports {
    pub(super) fn submit(&self, drop: super::apps_wire::WindowDrop, app: String) -> io::Result<()> {
        self.0.try_send(DropFiles {
            target: Some((drop.id, app)),
            ids: vec![drop.token], files: Vec::new(),
            x: drop.x.into(), y: drop.y.into(),
        }).map_err(|_| wire::fail("Window drop queue unavailable"))
    }
}

struct DropFiles {
    target: Option<(u64, String)>,
    ids: Vec<String>,
    files: Vec<PathBuf>,
    x: u64,
    y: u64,
}

enum Update {
    Failure(String),
    Armed(bool),
    Drop(DropFiles),
}

/// Owned by the helper's UI thread, which pumps OLE while the network thread copies files.
/// Field order ensures edge windows and COM target drop before `OleUninitialize`.
pub struct Desktop {
    windows: Vec<OwnedWindow>,
    _target: ComPtr,
    offered: Arc<AtomicBool>,
    updates: mpsc::Receiver<Update>,
    last_update: Instant,
    edge_state: Option<(bool, i32, i32)>,
    press: PressWake,
    imports: mpsc::SyncSender<DropFiles>,
    _ole: OleInitGuard,
}

// The idle network interval can exceed a complete drag. Wake the poller
// once per local button press without polling the host more often at rest.
struct PressWake {
    down: bool,
    signal: mpsc::SyncSender<()>,
}

impl PressWake {
    fn observe(&mut self, down: bool) {
        if down && !self.down {
            let _ = self.signal.try_send(());
        }
        self.down = down;
    }
}

impl Desktop {
    pub(super) fn imports(&self) -> Imports { Imports(self.imports.clone()) }

    pub fn open(client: Client, notify: Hwnd) -> io::Result<Self> {
        let ole = OleInitGuard::init().map_err(|_| wire::fail("Could not initialize Windows OLE"))?;
        let (files, receiver) = mpsc::channel();
        let (send, updates) = mpsc::channel();
        let (signal, wake) = mpsc::sync_channel(1);
        let (imports, pending) = mpsc::sync_channel(16);
        let offered = Arc::new(AtomicBool::new(false));
        let target = com::create_drop_target(Target {
            files,
            offered: offered.clone(),
            accepted: AtomicBool::new(false),
        });
        let mut desktop = Self {
            windows: Vec::new(),
            _target: target,
            offered,
            updates,
            last_update: Instant::now(),
            edge_state: None,
            press: PressWake { down: false, signal },
            imports,
            _ole: ole,
        };
        for _ in 0..4 {
            let window = OwnedWindow::create_popup(
                LAYERED_NOACTIVATE_TOPMOST,
                "STATIC",
                "",
                w32::WS_POPUP | w32::SS_NOTIFY,
                0,
                0,
                EDGE_PIXELS,
                EDGE_PIXELS,
            )?;
            let hwnd = window.hwnd();
            desktop.windows.push(window);
            w32::set_layered_alpha(hwnd, 1);
            com::register_drag_drop(hwnd, &desktop._target)
                .map_err(|_| wire::fail("Could not register Windows drag boundary"))?;
        }
        // Each incoming drop runs on its own STA thread so concurrent async Explorer copies
        // can pump COM RPC messages until finished without blocking new drops or clipboard sync.
        let errors = send.clone();
        let import_client = client.clone();
        thread::spawn(move || {
            while let Ok(drop) = pending.recv() {
                let errors = errors.clone();
                let client = import_client.clone();
                thread::spawn(move || {
                    w32::set_thread_dpi_aware_per_monitor_v2();
                    let result = OleInitGuard::init().and_then(|_ole| import(&client, drop));
                    if let Err(error) = result {
                        let _ = errors.send(Update::Failure(format!("import: {error}")));
                    }
                });
            }
        });
        let exporter = client.clone();
        let failures = send.clone();
        thread::spawn(move || {
            while let Ok(files) = receiver.recv() {
                if let Err(error) = export(&exporter, files) {
                    if failures.send(Update::Failure(error.to_string())).is_err() {
                        return;
                    }
                }
            }
        });
        let mut previous = false;
        thread::spawn(move || loop {
            let mut active = w32::is_key_down(w32::VK_LBUTTON);
            match poll(&client) {
                Ok((armed, drops)) => {
                    active |= armed || !drops.is_empty();
                    if send.send(Update::Armed(armed)).is_err() {
                        return;
                    }
                    if armed != previous {
                        previous = armed;
                        let _ = w32::post_message(notify, super::window::WM_DRAG_STATE, 0, 0);
                    }
                    for drop in drops {
                        // Dispatch immediately without pre-copying to Downloads\Qemu so
                        // Windows Explorer displays its native copy progress dialog at once.
                        if send.send(Update::Drop(drop)).is_err() {
                            return;
                        }
                    }
                }
                Err(_) => {
                    previous = false;
                    if send.send(Update::Armed(false)).is_err() {
                        return;
                    }
                }
            }
            let delay = if active {
                DRAG_POLL_ACTIVE_MS
            } else {
                DRAG_POLL_IDLE_MS
            };
            if let Err(mpsc::RecvTimeoutError::Disconnected) =
                wake.recv_timeout(Duration::from_millis(delay))
            {
                return;
            }
        });
        Ok(desktop)
    }

    pub fn tick(&mut self) {
        let down = w32::is_key_down(w32::VK_LBUTTON);
        self.press.observe(down);
        if !down {
            self.offered.store(false, Ordering::Release);
        }
        if self.last_update.elapsed() > Duration::from_millis(EDGE_STALE_MS) {
            self.edges(false);
        }
        while let Ok(update) = self.updates.try_recv() {
            self.last_update = Instant::now();
            match update {
                Update::Failure(error) => {
                    log_drag(&format!("transfer error: {error}"));
                }
                Update::Armed(armed) => self.edges(armed),
                Update::Drop(drop) => {
                    self.edges(false);
                    if let Err(error) = self.imports.try_send(drop) {
                        let text = format!("Windows drag queue: {error}. Files are in Downloads\\Qemu");
                        log_drag(&format!("import error: {text}"));
                    }
                }
            }
        }
    }

    fn edges(&mut self, armed: bool) {
        let w = w32::system_metrics(w32::SM_CXSCREEN);
        let h = w32::system_metrics(w32::SM_CYSCREEN);

        if self.edge_state == Some((armed, w, h)) {
            return;
        }
        self.edge_state = Some((armed, w, h));
        let positions = [
            (0, 0, EDGE_PIXELS, h),
            (w - EDGE_PIXELS, 0, EDGE_PIXELS, h),
            (0, 0, w, EDGE_PIXELS),
            (0, h - EDGE_PIXELS, w, EDGE_PIXELS),
        ];

        for (window, (x, y, w, h)) in self.windows.iter().zip(positions) {
            let hwnd = window.hwnd();
            w32::set_window_pos(hwnd, true, x, y, w, h, w32::SWP_NOACTIVATE);
            w32::show_window(
                hwnd,
                if armed {
                    w32::SW_SHOWNOACTIVATE
                } else {
                    w32::SW_HIDE
                },
            );
        }
        if armed && w32::is_key_down(w32::VK_LBUTTON) {
            // A fast drag may reach the edge before the next network poll.
            // Re-evaluate the newly visible OLE target without changing buttons.
            if let Some(point) = w32::cursor_pos() {
                if w > 1 && h > 1 {
                    mouse(
                        point.x.max(0) as u64 * wire::COORDINATE_MAX / (w - 1) as u64,
                        point.y.max(0) as u64 * wire::COORDINATE_MAX / (h - 1) as u64,
                        0,
                    );
                }
            }
        }
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        for window in &self.windows {
            com::revoke_drag_drop(window.hwnd());
        }
    }
}

fn export(client: &Client, files: Vec<PathBuf>) -> io::Result<()> {
    let (entries, _) = wire::collect_local_tree(
        &files,
        wire::MAX_CLIPBOARD_FILES,
        wire::MAX_FILE_BYTES,
    )?;
    let manifest: Vec<wire::StreamEntry> = entries
        .iter()
        .map(|e| wire::StreamEntry {
            relative_path: e.relative_path.clone(),
            is_dir: e.source.is_none(),
            size: e.size,
        })
        .collect();
    // Prefer direct FUSE streaming so dragging multi-GB files across the edge starts in < 5ms
    // and Ubuntu / Nautilus displays its own native copy progress dialog.
    if let Ok(mut stream) = client.connect(wire::GUEST_STREAM_EXPORT) {
        let offered = stream
            .write_all(&[wire::GUEST_EXPORT_DRAG])
            .and_then(|_| wire::write_stream_manifest(&mut stream, &manifest))
            .and_then(|_| stream.flush())
            .and_then(|_| wire::check_status(&mut stream));
        if offered.is_ok() {
            let sources: Vec<Option<PathBuf>> = entries.into_iter().map(|e| e.source).collect();
            thread::spawn(move || {
                super::virtual_stream::serve_guest_stream_reads(stream, sources);
            });
            return Ok(());
        }
    }
    // Fallback when host FUSE is unavailable.
    let mut stream = client.connect(wire::DRAG_EXPORT_TREE)?;
    wire::write_collected_tree(&mut stream, &entries, wire::MAX_FILE_BYTES)?;
    wire::check_status(&mut stream)
}

fn poll(client: &Client) -> io::Result<(bool, Vec<DropFiles>)> {
    let mut stream = client.connect(wire::DRAG_POLL)?;
    wire::check_status(&mut stream)?;
    let armed = wire::u64_read(&mut stream)? != 0;
    let count = wire::u64_read(&mut stream)?;

    if count > wire::MAX_QUEUE_FILES {
        return Err(wire::fail("Too many drops"));
    }
    let mut drops = Vec::new();

    for _ in 0..count {
        let x = wire::u64_read(&mut stream)?;
        let y = wire::u64_read(&mut stream)?;

        if x > wire::COORDINATE_MAX || y > wire::COORDINATE_MAX {
            return Err(wire::fail("Invalid drop position"));
        }
        let count = wire::u64_read(&mut stream)?;

        if count == 0 || count > wire::MAX_QUEUE_FILES {
            return Err(wire::fail("Invalid drop files"));
        }
        let mut ids = Vec::new();
        let mut files = Vec::new();

        for _ in 0..count {
            let id = wire::text_read(&mut stream)?;
            let name = wire::text_read(&mut stream)?;

            if !wire::valid_token_id(&id) {
                return Err(wire::fail("Invalid drop identity"));
            }
            wire::filename(&name)?;
            files.push(client.downloads.join(&id).join(name));
            ids.push(id);
        }
        drops.push(DropFiles { target: None, ids, files, x, y });
    }
    Ok((armed, drops))
}

impl DropFiles {
    fn point(&self) -> Point {
        let along = |value: u64, metric| {
            let last = (w32::system_metrics(metric) - 1).max(1) as u64;
            ((value * last + wire::COORDINATE_MAX / 2) / wire::COORDINATE_MAX) as i32
        };
        Point {
            x: along(self.x, w32::SM_CXSCREEN),
            y: along(self.y, w32::SM_CYSCREEN),
        }
    }
}

fn import(client: &Client, mut drop: DropFiles) -> io::Result<()> {
    let entries = if drop.ids.is_empty() { None } else {
        Some(super::virtual_stream::fetch_host_manifest(client, &drop.ids)?)
    };
    if let Some((id, app)) = &drop.target {
        let point = super::apps_guest::drop_point(*id, app, drop.x as u32, drop.y as u32)
            .ok_or_else(|| wire::fail("Shared window is closed or obscured"))?;
        let normalize = |pixel: i32, metric| {
            let extent = w32::system_metrics(metric);
            if pixel < 0 || pixel >= extent || extent < 2 { return Err(wire::fail("Drop outside screen")); }
            let last = (extent - 1) as u64;
            Ok((pixel as u64 * wire::COORDINATE_MAX + last / 2) / last)
        };
        drop.x = normalize(point.x, w32::SM_CXSCREEN)?;
        drop.y = normalize(point.y, w32::SM_CYSCREEN)?;
    }
    let point = drop.point();
    let screen_w = w32::system_metrics(w32::SM_CXSCREEN);
    let screen_h = w32::system_metrics(w32::SM_CYSCREEN);
    let hit_class = w32::window_from_point(point)
        .and_then(w32::window_class_name)
        .unwrap_or_else(|| "<none>".to_owned());
    let root_class = w32::window_from_point(point)
        .map(|w| w32::ancestor(w, w32::GA_ROOT))
        .and_then(w32::window_class_name)
        .unwrap_or_else(|| "<none>".to_owned());

    let desktop_hit = if drop.target.is_none() { desktop_at(point) } else { None };
    let desktop_dir = desktop_hit
        .and_then(|_| super::win32::shell::desktop_folder().ok());

    let (data, item_count, keepalive) = if let Some(entries) = entries {
        let count = entries.len();
        let provider = super::virtual_stream::VirtualFilesData::with_target_dir(
            client.clone(),
            entries,
            Vec::new(),
            drop.ids,
            desktop_dir.clone(),
        );
        let keepalive = provider.keepalive();
        let data = com::create_virtual_data_object(provider);
        (data, count, Some(keepalive))
    } else {
        let count = drop.files.len();
        (
            com::create_data_object(ShellDropDataObject::new(drop.files)),
            count,
            None,
        )
    };

    if let (Some(desktop_hwnd), Some(desktop_path)) = (desktop_hit, desktop_dir) {
        if let Some(pidl) = super::win32::shell::OwnedPidl::from_path(&desktop_path) {
            let res = com::drop_on_desktop(pidl.as_raw(), desktop_hwnd, &data, point);
            log_drag(&format!(
                "desktop virtual drop {item_count} entry(s) at ({},{}) screen=({}x{}) hit={hit_class} root={root_class} ok={}",
                point.x,
                point.y,
                screen_w,
                screen_h,
                res.is_ok()
            ));
            if res.is_ok() {
                std::mem::drop(data);
                pump_until_released(keepalive);
                super::win32::shell::notify_updatedir(&desktop_path);
                return Ok(());
            }
        }
    }

    let source = com::create_drop_source(Source {
        started: Instant::now(),
        first_poll: AtomicBool::new(false),
    });

    // Place a tiny nearly-transparent topmost popup under the drop point so the synthetic
    // LEFTDOWN lands on our STA thread (granting foreground + thread-local VK_LBUTTON state)
    // instead of starting a marquee selection inside Explorer or another target window.
    let launcher = OwnedWindow::create_popup(
        LAYERED_TOOL_TOPMOST,
        "STATIC",
        "",
        w32::WS_POPUP | w32::WS_VISIBLE | w32::SS_NOTIFY,
        (point.x - 8).max(0),
        (point.y - 8).max(0),
        16,
        16,
    )
    .ok();
    if let Some(popup) = &launcher {
        let hwnd = popup.hwnd();
        w32::set_layered_alpha(hwnd, 1);
        w32::set_window_pos(hwnd, true, (point.x - 8).max(0), (point.y - 8).max(0), 16, 16, 0);
        w32::show_window(hwnd, w32::SW_SHOW);
        w32::set_foreground_window(hwnd);
        w32::pump_pending_messages();
    }

    w32::set_cursor_pos(point.x, point.y);
    mouse(drop.x, drop.y, 2);
    for _ in 0..12 {
        w32::pump_pending_messages();
        if w32::is_key_down(w32::VK_LBUTTON) {
            thread::sleep(Duration::from_millis(5));
            w32::pump_pending_messages();
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    if let Some(popup) = &launcher {
        w32::show_window(popup.hwnd(), w32::SW_HIDE);
        w32::pump_pending_messages();
    }

    #[cfg(test)]
    if let Some(cursor) = w32::cursor_pos() {
        println!(
            "Cursor {},{}; window {:?}",
            cursor.x,
            cursor.y,
            w32::window_from_point(cursor)
        );
    }
    let (x, y) = (drop.x, drop.y);
    let release_mouse = thread::spawn(move || {
        // Nudge cursor by ~1px and back so DoDragDrop reliably dispatches DragEnter/DragOver.
        thread::sleep(Duration::from_millis(60));
        mouse(x.saturating_add(64).min(wire::COORDINATE_MAX), y, 0);
        thread::sleep(Duration::from_millis(40));
        mouse(x, y, 0);
        thread::sleep(Duration::from_millis(80));
        mouse(x, y, 4);
    });
    let (status, effect) = com::do_drag_drop(&data, &source, DROPEFFECT_COPY);
    let _ = release_mouse.join();
    mouse(x, y, 4);
    std::mem::drop(launcher);
    std::mem::drop(data);
    log_drag(&format!(
        "ole virtual drop {item_count} entry(s) at ({},{}) screen=({}x{}) hit={hit_class} root={root_class} status={status:#x} effect={effect}",
        point.x,
        point.y,
        screen_w,
        screen_h
    ));
    #[cfg(test)]
    println!("OLE result: {status:#x}; effect: {effect}");
    if !com::is_drop_succeeded(status, effect) {
        return Err(wire::fail("Windows drop target rejected the files"));
    }
    pump_until_released(keepalive);
    Ok(())
}

/// Keep this STA apartment alive and pumping COM RPC messages while Windows Explorer's
/// asynchronous copy thread still holds references to our `IDataObject` or `IStream`s.
fn pump_until_released(keepalive: Option<Arc<()>>) {
    let Some(keepalive) = keepalive else {
        return;
    };
    let mut idle_since: Option<Instant> = None;
    while Arc::strong_count(&keepalive) > 1 {
        if w32::pump_pending_messages() {
            idle_since = None;
        } else {
            let since = *idle_since.get_or_insert_with(Instant::now);
            if since.elapsed() > Duration::from_secs(300) {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
    }
}

fn desktop_at(point: Point) -> Option<Hwnd> {
    let hit = w32::window_from_point(point)?;
    if hit == w32::desktop_window() {
        return Some(hit);
    }
    let shell = w32::shell_window()?;
    // Explorer can host the desktop view inside Progman or a separate WorkerW (including
    // Windows 11 24H2/25H2 RaisedDesktop where WorkerW sits alongside Progman).
    let root = w32::ancestor(hit, w32::GA_ROOT);
    let desktop_pid = w32::window_thread_process_id(shell)?;
    let hit_pid = w32::window_thread_process_id(root)?;
    if desktop_pid == 0 || desktop_pid != hit_pid {
        return None;
    }
    if root == shell {
        return Some(root);
    }
    if w32::window_class_name(root).as_deref() != Some("WorkerW") {
        return None;
    }
    if let Some(view) = w32::find_window_ex(root, "SHELLDLL_DefView") {
        if view == hit || w32::is_child(view, hit) {
            return Some(root);
        }
    }
    match w32::window_class_name(hit).as_deref() {
        Some("WorkerW" | "SHELLDLL_DefView" | "SysListView32") => Some(root),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win32::shell;

    fn test_client() -> Client {
        Client {
            address: "127.0.0.1:1".to_owned(),
            token: String::new(),
            downloads: std::env::temp_dir(),
            receive_lock: Arc::new(std::sync::Mutex::new(())),
        }
    }

    #[test]
    fn a_press_wakes_the_poller_once_and_never_blocks_the_ui() {
        let (signal, wake) = mpsc::sync_channel(1);
        let mut press = PressWake { down: false, signal };
        press.observe(false);
        assert!(wake.try_recv().is_err());
        press.observe(true);
        assert!(wake.try_recv().is_ok());
        press.observe(true);
        assert!(wake.try_recv().is_err());
        for _ in 0..3 {
            press.observe(false);
            press.observe(true);
        }
        assert!(wake.try_recv().is_ok());
        assert!(wake.try_recv().is_err());
    }

    #[test]
    fn shell_id_list_resolves_files_from_different_folders() {
        let _ole = OleInitGuard::init().unwrap();
        let root = std::env::temp_dir().join(format!("qemu-shell-items-{}", std::process::id()));
        let files = [
            root.join("first").join("a café.txt"),
            root.join("second").join("b.txt"),
        ];
        for path in &files {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"drop payload").unwrap();
        }

        let bytes = shell_drop::shell_item_bytes(&files).unwrap();
        let read = |index: usize| {
            u32::from_le_bytes(bytes[index * 4..index * 4 + 4].try_into().unwrap()) as usize
        };
        assert_eq!(read(0), files.len());
        assert_eq!(&bytes[read(1)..read(1) + 2], &[0, 0]);
        for (index, file) in files.iter().enumerate() {
            let offset = read(index + 2);
            let resolved = shell::pidl_bytes_to_path(&bytes[offset..]).unwrap();
            assert_eq!(
                std::fs::canonicalize(resolved).unwrap(),
                std::fs::canonicalize(file).unwrap()
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "requires the signed-in Windows desktop with an empty center"]
    fn explorer_desktop_accepts_shell_file_drop() {
        let desktop = shell::desktop_folder().unwrap();
        let root = std::env::temp_dir().join(format!("qemu-explorer-drop-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let name = format!("Qemu Explorer drop {}.txt", std::process::id());
        let source = root.join(&name);
        let destination = desktop.join(name);
        let payload = b"Qemu Explorer desktop drop";
        std::fs::write(&source, payload).unwrap();
        {
            let _ole = OleInitGuard::init().unwrap();
            let center = Point {
                x: w32::system_metrics(w32::SM_CXSCREEN) / 2,
                y: w32::system_metrics(w32::SM_CYSCREEN) / 2,
            };
            assert!(
                desktop_at(center).is_some(),
                "Another window covers the desktop"
            );
            import(
                &test_client(),
                DropFiles {
                    target: None,
                    ids: Vec::new(),
                    files: vec![source.clone()],
                    x: wire::COORDINATE_MAX / 2,
                    y: wire::COORDINATE_MAX / 2,
                },
            )
            .unwrap();
        }
        for _ in 0..30 {
            if destination.is_file() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(std::fs::read(&destination).unwrap(), payload);
        assert_eq!(std::fs::read(source).unwrap(), payload);
        std::fs::remove_file(destination).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn native_ole_file_drop_preserves_sources() {
        let root = std::env::temp_dir().join(format!("qemu-ole-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("Unicode café.txt");
        std::fs::write(&file, b"OLE copy payload").unwrap();
        {
            let _ole = OleInitGuard::init().unwrap();
            let (send, receive) = mpsc::channel();
            let target = com::create_drop_target(Target {
                files: send,
                offered: Arc::new(AtomicBool::new(false)),
                accepted: AtomicBool::new(false),
            });
            let window = OwnedWindow::create_popup(
                w32::WS_EX_TOPMOST,
                "STATIC",
                "Qemu OLE fixture",
                w32::WS_POPUP | w32::WS_VISIBLE | w32::SS_NOTIFY,
                100,
                100,
                300,
                200,
            )
            .unwrap();
            let hwnd = window.hwnd();
            com::register_drag_drop(hwnd, &target).unwrap();
            w32::set_window_pos(hwnd, true, 100, 100, 300, 200, 0);
            w32::show_window(hwnd, w32::SW_SHOW);
            w32::set_foreground_window(hwnd);
            for _ in 0..20 {
                w32::pump_pending_messages();
                thread::sleep(Duration::from_millis(10));
            }
            println!("Fixture window {hwnd:?}");
            let data = com::create_data_object(ShellDropDataObject::new(vec![file.clone()]));
            assert_eq!(
                extract_paths(&DataObjectRef::from_com_ptr(&data)).unwrap(),
                vec![file.clone()]
            );
            drop(data);
            let result = import(
                &test_client(),
                DropFiles {
                    target: None,
                    ids: Vec::new(),
                    files: vec![file.clone()],
                    x: 150 * wire::COORDINATE_MAX
                        / (w32::system_metrics(w32::SM_CXSCREEN) - 1) as u64,
                    y: 150 * wire::COORDINATE_MAX
                        / (w32::system_metrics(w32::SM_CYSCREEN) - 1) as u64,
                },
            );
            let copied = receive.recv_timeout(Duration::from_secs(3));
            com::revoke_drag_drop(hwnd);
            drop(window);
            drop(target);
            result.unwrap();
            assert_eq!(copied.unwrap(), vec![file.clone()]);
        }
        assert_eq!(std::fs::read(file).unwrap(), b"OLE copy payload");
        std::fs::remove_dir_all(root).unwrap();
    }
}
