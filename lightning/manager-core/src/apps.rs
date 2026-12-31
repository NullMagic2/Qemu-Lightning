//! Module: lightning.manager.apps
//! Purpose: Keep authenticated guest-window snapshots and per-application permissions.
//! Created: 2026-10-08
//! Architecture: The tools service owns I/O; the interface only receives bounded snapshots.
pub use lightning_protocol::apps_wire as wire;
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    net::TcpStream,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    pub connected: bool,
    #[serde(default)]
    pub can_close: bool,
    pub windows: Vec<wire::AppWindow>,
    pub enabled: Vec<String>,
    pub frames: Vec<wire::Frame>,
    #[serde(default)]
    pub icons: Vec<wire::AppIcon>,
}
/// Local UI subscription. It cannot keep a VM alive or cross the remote protocol.
pub type Live = std::sync::Weak<Mutex<State>>;

pub enum Update {
    Frames(Vec<wire::Frame>),
    Strips(Vec<wire::FrameUpdate>),
    List(Snapshot),
}

/// A share belongs to this running VM bridge only. Never reopen it from disk.
#[derive(Default)]
pub struct State {
    listener: Option<std::task::Waker>,
    list_changed: bool,
    enabled: BTreeSet<String>,
    windows: Vec<wire::AppWindow>,
    icons: BTreeMap<String, wire::AppIcon>,
    icons_dirty: bool,
    frames: Vec<wire::Frame>,
    strips: Vec<wire::FrameUpdate>,
    inputs: Vec<wire::Input>,
    seen: Option<Instant>,
    streaming: bool,
    desktop: bool,
    /// Size of the host's live zero-copy GPU DMA-BUF scanout, when available.
    gpu_scanout_size: Option<(u32, u32)>,
    /// Shared window IDs whose focus group is currently active on the host (`None` until UI attaches).
    active_windows: Option<BTreeSet<u64>>,
    /// Windows that have already delivered at least one fallback pixel frame since appearing.
    initial_sent: BTreeSet<u64>,
    drops: std::collections::VecDeque<wire::WindowDrop>,
    idle: u8,
    activity: Arc<Condvar>,
}
impl State {
    fn expire(&mut self) {
        if self.seen.is_some() && !self.connected() {
            self.seen = None;
            self.windows.clear();
            self.icons.clear();
            self.icons_dirty = false;
            self.enabled.clear();
            self.inputs.clear();
            self.drops.clear();
            self.frames.clear();
            self.strips.clear();
            self.active_windows = None;
            self.initial_sent.clear();
            self.idle = 0;
        }
    }

    pub fn set_gpu_scanout_size(&mut self, size: Option<(u32, u32)>) {
        if self.gpu_scanout_size != size {
            self.gpu_scanout_size = size;
            self.idle = 0;
            self.activity.notify_one();
        }
    }

    pub fn set_active_windows(&mut self, active: BTreeSet<u64>) {
        if self.active_windows.as_ref() == Some(&active) {
            return;
        }
        let gained = match &self.active_windows {
            Some(prev) => active.iter().any(|id| !prev.contains(id)),
            None => !active.is_empty(),
        };
        self.active_windows = Some(active);
        if gained {
            self.idle = 0;
            self.activity.notify_all();
        }
    }

    pub fn connected(&self) -> bool {
        self.seen.is_some_and(|seen| seen.elapsed() < Duration::from_secs(3))
    }

    pub fn queue_drop(&mut self, drop: wire::WindowDrop) -> Result<()> {
        ensure!(self.desktop, "Update Windows Guest Tools to drop files into shared windows.");
        ensure!(self.connected() && self.windows.iter().any(|w|
            w.id == drop.id && !w.minimized && self.enabled.contains(&w.application)),
            "The shared window is no longer available.");
        ensure!(self.drops.len() < 16, "Too many pending window drops.");
        self.drops.push_back(drop);
        self.activity.notify_one();
        Ok(())
    }

    pub fn input(&mut self, input: wire::Input) {
        if self.connected() && wire::valid_input(&input) && self.windows.iter().any(|w|
            w.id == input.id && self.enabled.contains(&w.application))
        {
            wire::queue_input(&mut self.inputs, input);
            self.activity.notify_one();
        }
    }

    pub fn poll_update(&mut self, cx: &std::task::Context<'_>) -> std::task::Poll<Option<Update>> {
        if self.frames.is_empty() && self.strips.is_empty() && !self.list_changed {
            self.listener = Some(cx.waker().clone());
            return std::task::Poll::Pending;
        }
        if self.list_changed {
            return std::task::Poll::Ready(self.snapshot(None, Vec::new()).ok().map(Update::List));
        }
        if !self.frames.is_empty() {
            return std::task::Poll::Ready(Some(Update::Frames(std::mem::take(&mut self.frames))));
        }
        std::task::Poll::Ready(Some(Update::Strips(std::mem::take(&mut self.strips))))
    }

    pub fn snapshot(
        &mut self,
        change: Option<(String, bool)>,
        inputs: Vec<wire::Input>,
    ) -> Result<Snapshot> {
        self.expire();
        let connected = self.connected();
        let changed_share = change.is_some();

        if let Some((application, enabled)) = change {
            ensure!(
                self.windows.iter().any(|w| w.application == application)
                    || self.enabled.contains(&application),
                "Application is no longer available"
            );

            if enabled {
                ensure!(
                    self.enabled.len() < wire::MAX_SHARED || self.enabled.contains(&application),
                    "Share up to four applications at a time"
                );
                self.enabled.insert(application);
            } else {
                self.enabled.remove(&application);
            }
            self.idle = 0;
            self.activity.notify_one();
            self.drops.retain(|d| self.windows.iter().any(|w|
                w.id == d.id && self.enabled.contains(&w.application)));
            self.inputs.retain(|input| self.windows.iter().any(|w|
                w.id == input.id && self.enabled.contains(&w.application)));
            self.frames.retain(|f| self.windows.iter().any(|w|
                w.id == f.id && self.enabled.contains(&w.application)));
            self.strips.retain(|u| {
                let id = match u {
                    wire::FrameUpdate::Full(f) => f.id,
                    wire::FrameUpdate::Strip { id, .. } => *id,
                };
                self.windows.iter().any(|w| w.id == id && self.enabled.contains(&w.application))
            });
        }
        ensure!(inputs.len() <= wire::MAX_INPUT, "Input queue too large");
        for input in inputs {
            ensure!(wire::valid_input(&input), "Invalid application input");
            self.input(input);
        }
        let include_icons =
            connected && (changed_share || !self.list_changed || std::mem::take(&mut self.icons_dirty));
        self.list_changed = false;
        if !connected {
            self.strips.clear();
        }
        Ok(Snapshot {
            connected,
            can_close: connected && self.streaming,
            windows: if connected {
                self.windows.clone()
            } else {
                Vec::new()
            },
            enabled: self.enabled.iter().cloned().collect(),
            frames: if connected {
                std::mem::take(&mut self.frames)
            } else {
                self.frames.clear();
                Vec::new()
            },
            icons: if include_icons {
                self.icons.values().cloned().collect()
            } else {
                Vec::new()
            },
        })
    }
}
/// No mutex is held during guest socket I/O. Only this authenticated operation
/// accepts frames; a guest cannot choose the host files or native window handles.
pub fn serve(stream: &mut TcpStream, state: &Arc<Mutex<State>>) -> Result<()> {
    serve_connection(stream, state, wire::OPERATION)
}

pub fn serve_connection(stream: &mut TcpStream, state: &Arc<Mutex<State>>, operation: u8) -> Result<()> {
    let streaming = operation != wire::OPERATION;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    stream.write_all(&[crate::transfers::wire::SUCCESS])?;
    let mut reader = std::io::BufReader::with_capacity(64 * 1024, stream.try_clone()?);
    let mut writer = std::io::BufWriter::new(stream);
    let mut dims: BTreeMap<u64, (u32, u32)> = BTreeMap::new();
    loop {
        let active = exchange_frames(&mut reader, &mut writer, state, operation, &mut dims)?;
        if !streaming || !active {
            return Ok(());
        }
    }
}

// Windows queries the live button state when it dispatches mouse motion.
// If an entire drag arrived during one capture, let the app process the
// press, motion and release separately. Ordinary clicks remain a single batch.
fn drag_boundary(inputs: &[wire::Input]) -> Option<usize> {
    use wire::{BUTTON_DOWN, BUTTON_UP, POINTER, RESIZE, RESTORE_WINDOW};
    for (i, pair) in inputs.windows(2).enumerate() {
        let (a, b) = (&pair[0], &pair[1]);
        if a.id != b.id { continue; }
        match (a.kind, b.kind) {
            (RESTORE_WINDOW, RESIZE) => return Some(i + 1),
            (BUTTON_DOWN, POINTER) => {
                let origin = i.checked_sub(1).map(|j| &inputs[j]);
                if origin.is_some_and(|p| p.kind == POINTER && p.id == a.id && (p.a, p.b) == (b.a, b.b)) {
                    continue;
                }
                return Some(i + 1);
            }
            (POINTER, BUTTON_UP) if i == 0 || inputs[i - 1].kind != BUTTON_DOWN => return Some(i + 1),
            _ => {}
        }
    }
    None
}

fn exchange_frames(
    reader: &mut impl std::io::Read,
    writer: &mut impl Write,
    state: &Mutex<State>,
    operation: u8,
    dims: &mut BTreeMap<u64, (u32, u32)>,
) -> Result<bool> {
    let streaming = operation != wire::OPERATION;
    // Older helpers can still advertise a transient as a titled app.
    let mut windows = wire::read_windows(reader)?;
    let v2 = operation == wire::APP_STREAM_V2;
    let desktop = operation == wire::APP_STREAM || v2;
    if desktop {
        wire::read_desktop(reader, &mut windows)?;
    } else if operation == wire::WINDOW_STREAM {
        wire::read_states(reader, &mut windows)?;
    }
    if v2 {
        wire::read_geometry(reader, &mut windows)?;
    }
    let new_icons = if v2 {
        wire::read_icons(reader)?
    } else {
        Vec::new()
    };
    windows.retain(|window| !wire::popup_title(&window.title));
    let (selected, need_pixels_mask, inputs, pending_drop) = {
        let mut state = state
            .lock()
            .map_err(|_| anyhow::anyhow!("Application state unavailable"))?;
        state.expire();
        let mut icons_changed = false;
        for icon in new_icons {
            let replace = state
                .icons
                .get(&icon.application)
                .is_none_or(|old| old != &icon);
            if replace {
                state.icons.insert(icon.application.clone(), icon);
                icons_changed = true;
            }
        }
        state.icons_dirty |= icons_changed;
        // A recycled HWND must never inherit pending input for another app.
        let changed =
            !state.connected() || state.streaming != streaming || state.windows != windows || icons_changed;
        // The guest waits for this reply before each PrintWindow capture.
        // Back off only on an unchanged stream. Input wakes the wait without
        // waiting for a timer or holding the mutex during socket I/O.
        if changed || !state.inputs.is_empty() || !state.drops.is_empty() {
            state.idle = 0;
        } else if streaming && state.idle >= 8 {
            let activity = state.activity.clone();
            (state, _) = activity
                .wait_timeout(state, Duration::from_millis(50))
                .map_err(|_| anyhow::anyhow!("Application state unavailable"))?;
            if !state.inputs.is_empty() || !state.drops.is_empty() {
                state.idle = 0;
            }
        }
        if changed {
            // Closing the last window must not share the next launch automatically.
            state.enabled.retain(|app| windows.iter().any(|w| &w.application == app));
            state.icons.retain(|app, _| windows.iter().any(|w| &w.application == app));
            state.list_changed = true;
        }
        state.streaming = streaming;
        state.desktop = desktop;
        let previous = std::mem::replace(&mut state.windows, windows);
        state.seen = Some(Instant::now());
        let selected: Vec<u64> = state
            .windows
            .iter()
            .filter(|w| state.enabled.contains(&w.application))
            .take(wire::MAX_SHARED)
            .map(|w| w.id)
            .collect();
        state.initial_sent.retain(|id| selected.contains(id));
        let scanout = state.gpu_scanout_size;
        let mut need_pixels_mask = 0u32;
        for (i, &id) in selected.iter().enumerate() {
            let can_direct = v2
                && scanout.is_some_and(|(sw, sh)| {
                    state.windows.iter().any(|w| {
                        w.id == id
                            && w.direct
                            && !w.minimized
                            && w.x >= 0
                            && w.y >= 0
                            && w.width > 0
                            && w.height > 0
                            && (w.x as u32).saturating_add(w.width) <= sw
                            && (w.y as u32).saturating_add(w.height) <= sh
                    })
                });
            let should_capture = state
                .active_windows
                .as_ref()
                .is_none_or(|active| active.contains(&id) || !state.initial_sent.contains(&id));
            if !can_direct && should_capture {
                need_pixels_mask |= 1u32 << i;
            }
        }
        let mut inputs = std::mem::take(&mut state.inputs);
        inputs.retain(|input| {
            (streaming || input.kind != wire::CLOSE_WINDOW)
                && (v2 || !matches!(input.kind, wire::MAXIMIZE_WINDOW | wire::DRAG_EDGE))
                && selected.contains(&input.id)
                && previous.iter().any(|old| {
                    old.id == input.id
                        && state
                            .windows
                            .iter()
                            .any(|w| w.id == old.id && w.application == old.application)
                })
        });
        if let Some(cut) = drag_boundary(&inputs) {
            state.inputs = inputs.split_off(cut);
        }
        let mut pending = std::mem::take(&mut state.drops);
        pending.retain(|d| {
            desktop
                && selected.contains(&d.id)
                && previous.iter().any(|old| {
                    old.id == d.id
                        && state.windows.iter().any(|w| {
                            w.id == d.id && w.application == old.application && !w.minimized
                        })
                })
        });
        let drop = pending.pop_front();
        state.drops = pending;
        (selected, need_pixels_mask, inputs, drop)
    };
    wire::put(writer, selected.len() as u32)?;
    for id in &selected {
        wire::put_identity(writer, *id)?;
    }
    if v2 {
        wire::put(writer, need_pixels_mask)?;
    }
    wire::write_inputs(writer, &inputs)?;
    if desktop {
        wire::write_drop(writer, pending_drop.as_ref())?;
    }
    writer.flush()?;
    let count = wire::count(reader, selected.len())?;
    let mut updates = Vec::with_capacity(count);
    let mut seen_ids = Vec::with_capacity(count);
    dims.retain(|id, _| selected.contains(id));

    for _ in 0..count {
        let update = if v2 {
            match wire::read_update_v2(reader)? {
                wire::FrameUpdate::Full(f) => {
                    dims.insert(f.id, (f.width, f.height));
                    wire::FrameUpdate::Full(f)
                }
                wire::FrameUpdate::Strip {
                    id,
                    width,
                    height,
                    dpi,
                    y,
                    rows,
                    rgb,
                } => {
                    if dims.get(&id) != Some(&(width, height)) {
                        return Err(wire::invalid().into());
                    }
                    wire::FrameUpdate::Strip {
                        id,
                        width,
                        height,
                        dpi,
                        y,
                        rows,
                        rgb,
                    }
                }
            }
        } else if streaming {
            wire::FrameUpdate::Full(wire::read_update(reader)?)
        } else {
            wire::FrameUpdate::Full(wire::read_frame(reader)?)
        };
        let id = match &update {
            wire::FrameUpdate::Full(f) => f.id,
            wire::FrameUpdate::Strip { id, .. } => *id,
        };
        ensure!(
            selected.contains(&id) && !seen_ids.contains(&id),
            "Unrequested application frame"
        );
        seen_ids.push(id);
        updates.push(update);
    }
    let mut state = state
        .lock()
        .map_err(|_| anyhow::anyhow!("Application state unavailable"))?;
    // An unchanged window has no record in this update. Keep its latest
    // unconsumed frame until the UI takes it, including the very first one.
    state.idle = if count == 0 { state.idle.saturating_add(1) } else { 0 };
    state.frames.retain(|old| selected.contains(&old.id));
    state.strips.retain(|old| match old {
        wire::FrameUpdate::Full(f) => selected.contains(&f.id),
        wire::FrameUpdate::Strip { id, .. } => selected.contains(id),
    });
    for update in updates {
        match update {
            wire::FrameUpdate::Full(frame) => {
                state.initial_sent.insert(frame.id);
                state.frames.retain(|old| old.id != frame.id);
                state.strips.retain(|old| match old {
                    wire::FrameUpdate::Full(f) => f.id != frame.id,
                    wire::FrameUpdate::Strip { id, .. } => *id != frame.id,
                });
                state.frames.push(frame);
            }
            wire::FrameUpdate::Strip {
                id,
                width,
                height,
                dpi,
                y,
                rows,
                rgb,
            } => {
                state.initial_sent.insert(id);
                if let Some(full) = state
                    .frames
                    .iter_mut()
                    .find(|f| f.id == id && f.width == width && f.height == height)
                {
                    let row_bytes = width as usize * 3;
                    let start = y as usize * row_bytes;
                    let end = (y + rows) as usize * row_bytes;
                    full.rgb[start..end].copy_from_slice(&rgb);
                    full.dpi = dpi;
                } else {
                    state.strips.push(wire::FrameUpdate::Strip {
                        id,
                        width,
                        height,
                        dpi,
                        y,
                        rows,
                        rgb,
                    });
                }
            }
        }
    }
    state.seen = Some(Instant::now());
    if state.list_changed || count != 0 {
        if let Some(waker) = state.listener.take() {
            drop(state);
            waker.wake();
        }
    }
    Ok(!selected.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Cursor, Read},
        net::TcpListener,
        thread,
    };
    #[test]
    fn restore_and_resize_split_across_batches() {
        let batch = [
            wire::Input {
                id: 7,
                kind: wire::RESTORE_WINDOW,
                a: 0,
                b: 0,
            },
            wire::Input {
                id: 7,
                kind: wire::RESIZE,
                a: 965,
                b: 570,
            },
        ];
        assert_eq!(drag_boundary(&batch), Some(1));
    }
    #[test]
    fn frame_codec_rejects_oversized_dimensions_and_runs() {
        let frame = wire::Frame {
            dpi: 96,
            id: 7,
            width: 2,
            height: 2,
            rgb: vec![33; 12],
        };
        let mut bytes = Vec::new();
        wire::write_frame(&mut bytes, &frame).unwrap();
        assert_eq!(
            wire::read_frame(&mut Cursor::new(&bytes)).unwrap().rgb,
            frame.rgb
        );
        let mut truncated = bytes.clone();
        truncated.pop();
        assert!(wire::read_frame(&mut Cursor::new(truncated)).is_err());
        bytes[16..20].copy_from_slice(&5u32.to_le_bytes());
        assert!(wire::read_frame(&mut Cursor::new(bytes)).is_err());
        assert_eq!(wire::pixel_bytes(3840, 2160).unwrap(), 3840 * 2160 * 3);
        assert!(wire::pixel_bytes(4097, 720).is_err());
        assert!(wire::pixel_bytes(1280, 2161).is_err());
        assert!(wire::pixel_bytes(0, 2).is_err());
        assert!(!wire::valid_input(&wire::Input {
            id: 7,
            kind: wire::KEY_DOWN,
            a: 256,
            b: 0
        }));
    }
    fn exchange(state: Arc<Mutex<State>>, send_frame: bool) -> (Vec<u64>, Vec<wire::Input>, bool) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server =
            thread::spawn(move || serve(&mut listener.accept().unwrap().0, &state).is_ok());
        let mut client = TcpStream::connect(address).unwrap();
        let mut status = [0];
        client.read_exact(&mut status).unwrap();
        assert_eq!(status, [0]);
        wire::write_windows(
            &mut client,
            &[wire::AppWindow {
                id: 7,
                application: "C:\\App.exe".into(),
                title: "Test app".into(),
                ..Default::default()
            }, wire::AppWindow {
                id: 8,
                application: "C:\\App.exe".into(),
                title: "PopupHost".into(),
                ..Default::default()
            }],
        )
        .unwrap();
        let selected = (0..wire::count(&mut client, wire::MAX_SHARED).unwrap())
            .map(|_| wire::identity(&mut client).unwrap())
            .collect();
        let inputs = wire::read_inputs(&mut client).unwrap();
        let mut payload = Vec::new();
        wire::put(&mut payload, u32::from(send_frame)).unwrap();
        if send_frame {
            wire::write_frame(
                &mut payload,
                &wire::Frame {
                    dpi: 96,
                    id: 7,
                    width: 2,
                    height: 2,
                    rgb: vec![33; 12],
                },
            )
            .unwrap();
        }
        let sent = client.write_all(&payload).is_ok();
        (selected, inputs, sent && server.join().unwrap())
    }
    #[test]
    fn sharing_and_input_are_scoped_to_the_session_and_application() {
        let state = Arc::new(Mutex::new(State::default()));
        let (ids, _, ok) = exchange(state.clone(), false);
        assert!(ok && ids.is_empty());
        state
            .lock()
            .unwrap()
            .snapshot(
                Some(("C:\\App.exe".into(), true)),
                vec![
                    wire::Input {
                        id: 7,
                        kind: wire::POINTER,
                        a: 10,
                        b: 20,
                    },
                    wire::Input {
                        id: 99,
                        kind: wire::KEY_DOWN,
                        a: 13,
                        b: 0,
                    },
                ],
            )
            .unwrap();
        let (ids, inputs, ok) = exchange(state.clone(), true);
        assert!(ok);
        assert_eq!(ids, [7]);
        assert_eq!(inputs.len(), 1);
        assert_eq!(inputs[0].id, 7);
        let snapshot = state.lock().unwrap().snapshot(None, Vec::new()).unwrap();
        assert_eq!(snapshot.frames.len(), 1);
        assert!(State::default().enabled.is_empty());
        state
            .lock()
            .unwrap()
            .snapshot(Some(("C:\\App.exe".into(), false)), Vec::new())
            .unwrap();
        let (_, _, ok) = exchange(state, true);
        assert!(!ok, "Unselected frames must be rejected");
    }

    #[test]
    fn fast_drag_preserves_held_motion_without_delaying_clicks() {
        use wire::{Input, BUTTON_DOWN, BUTTON_UP, POINTER};
        let event = |kind, a| Input { id: 1, kind, a, b: 0 };
        let mut events = [event(POINTER, 100), event(BUTTON_DOWN, 1),
            event(POINTER, 100), event(BUTTON_UP, 1)];
        assert_eq!(drag_boundary(&events), None);
        events[2].a = 500;
        assert_eq!(drag_boundary(&events), Some(2));
        assert_eq!(drag_boundary(&events[2..]), Some(1));
        assert_eq!(drag_boundary(&events[3..]), None);
    }

    #[test]
    fn only_live_shared_windows_accept_drops_and_unsharing_revokes_them() {
        let mut state = State::default();
        state.seen = Some(Instant::now());
        state.windows.push(wire::AppWindow {
            id: 7, application: "editor.exe".into(), title: "Editor".into(),
            ..Default::default()
        });
        let item = || wire::WindowDrop { id: 7, x: 5, y: 0, token: "a".repeat(32) };
        assert!(state.queue_drop(item()).is_err());
        state.desktop = true;
        assert!(state.queue_drop(item()).is_err());
        state.snapshot(Some(("editor.exe".into(), true)), vec![]).unwrap();
        state.queue_drop(item()).unwrap();
        state.snapshot(Some(("editor.exe".into(), false)), vec![]).unwrap();
        assert!(state.drops.is_empty());
    }

    #[test]
    fn expired_session_drops_shares_and_pending_input_before_reconnecting() {
        let mut state = State::default();
        state.windows.push(wire::AppWindow {
            id: 7, application: "editor.exe".into(), title: "Editor".into(),
            ..Default::default()
        });
        state.seen = Some(Instant::now());
        state.snapshot(Some(("editor.exe".into(), true)),
            vec![wire::Input { id: 7, kind: wire::BUTTON_DOWN, a: 1, b: 0 }]).unwrap();
        assert_eq!(state.inputs.len(), 1);
        state.seen = Some(Instant::now() - Duration::from_secs(4));
        let snapshot = state.snapshot(None, vec![]).unwrap();
        assert!(!snapshot.connected && snapshot.enabled.is_empty() && snapshot.windows.is_empty());
        assert!(state.inputs.is_empty());
    }

    #[test]
    fn updates_preserve_unread_frames_and_reject_recycled_close_targets() {
        let mut state = State::default();
        state.enabled.insert("a.exe".into());
        let state = Mutex::new(state);
        let exchange = |app: &str, frames: &[u64]| {
            let mut request = Vec::new();
            let windows = [1, 2].map(|id| wire::AppWindow {
                id, application: app.into(), title: id.to_string(),
                ..Default::default()
            });
            wire::write_windows(&mut request, &windows).unwrap();
            wire::put(&mut request, frames.len() as u32).unwrap();
            for &id in frames {
                wire::write_update(&mut request, &wire::Frame {
                    id, width: 2, height: 2, dpi: 120, rgb: vec![id as u8; 12],
                }).unwrap();
            }
            let mut answer = Vec::new();
            let mut dims = BTreeMap::new();
            assert!(exchange_frames(&mut Cursor::new(request), &mut answer, &state, wire::STREAM, &mut dims).unwrap());
            let mut reply = Cursor::new(answer);
            assert_eq!(wire::number(&mut reply).unwrap(), 2);
            assert_eq!(wire::identity(&mut reply).unwrap(), 1);
            assert_eq!(wire::identity(&mut reply).unwrap(), 2);
            wire::read_inputs(&mut reply).unwrap()
        };
        exchange("a.exe", &[1, 2]);
        exchange("a.exe", &[2]);
        exchange("a.exe", &[]);
        let close = wire::Input { id: 1, kind: wire::CLOSE_WINDOW, a: 0, b: 0 };
        let snapshot = state.lock().unwrap().snapshot(None, vec![close.clone()]).unwrap();
        assert_eq!(snapshot.frames.len(), 2);
        assert!(snapshot.can_close);
        let delivered = exchange("a.exe", &[]);
        assert_eq!(delivered.len(), 1);
        assert_eq!((delivered[0].kind, delivered[0].id), (wire::CLOSE_WINDOW, 1));
        state.lock().unwrap().snapshot(None, vec![close]).unwrap();
        state.lock().unwrap().enabled.insert("b.exe".into());
        assert!(exchange("b.exe", &[]).is_empty());
        assert!(!state.lock().unwrap().enabled.contains("a.exe"));
    }
    #[test]
    fn one_wakeup_per_burst_and_no_wakeup_for_idle_windows() {
        use std::{sync::atomic::{AtomicUsize, Ordering}, task::{Context, Poll, Wake, Waker}};
        struct Counter(AtomicUsize);
        impl Wake for Counter {
            fn wake(self: Arc<Self>) { self.0.fetch_add(1, Ordering::Relaxed); }
        }
        let counter = Arc::new(Counter(AtomicUsize::new(0)));
        let waker = Waker::from(counter.clone());
        let cx = Context::from_waker(&waker);
        let mut state = State::default();
        state.enabled.insert("test.exe".into());
        let state = Mutex::new(state);
        let poll = || state.lock().unwrap().poll_update(&cx);
        let send = |color: Option<u8>| {
            let mut bytes = Vec::new();
            wire::write_windows(&mut bytes, &[wire::AppWindow {
                id: 1, application: "test.exe".into(), title: "Test".into(),
                ..Default::default()
            }]).unwrap();
            wire::put(&mut bytes, u32::from(color.is_some())).unwrap();
            if let Some(value) = color {
                wire::write_update(&mut bytes, &wire::Frame {
                    id: 1, width: 10, height: 10, dpi: 96, rgb: vec![value; 300],
                }).unwrap();
            }
            let mut dims = BTreeMap::new();
            exchange_frames(&mut Cursor::new(bytes), &mut Vec::new(), &state, wire::STREAM, &mut dims).unwrap();
        };
        assert!(poll().is_pending());
        send(None);
        assert!(matches!(poll(), Poll::Ready(Some(Update::List(_)))));
        assert!(poll().is_pending());
        send(None);
        assert_eq!(counter.0.load(Ordering::Relaxed), 1);
        for value in 0..100 { send(Some(value)); }
        assert_eq!(counter.0.load(Ordering::Relaxed), 2);
        let Poll::Ready(Some(Update::Frames(frames))) = poll() else { panic!("expected frames") };
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].rgb, vec![99; 300]);
        assert!(poll().is_pending());
    }

    #[test]
    fn v2_strips_patch_unread_frames_and_stream_partial_rows_without_full_clones() {
        use std::task::{Context, Poll, Waker};
        let cx = Context::from_waker(Waker::noop());
        let mut state = State::default();
        state.enabled.insert("notepad.exe".into());
        let state = Mutex::new(state);
        let mut dims = BTreeMap::new();

        let send_v2 = |dims: &mut BTreeMap<u64, (u32, u32)>, payload: Vec<u8>| {
            let mut packet = Vec::new();
            let windows = [wire::AppWindow {
                id: 7,
                application: "notepad.exe".into(),
                title: "Notepad".into(),
                width: 4,
                height: 4,
                dpi: 96,
                ..Default::default()
            }];
            wire::write_windows(&mut packet, &windows).unwrap();
            wire::write_desktop(&mut packet, &windows).unwrap();
            wire::write_geometry(&mut packet, &windows).unwrap();
            wire::write_icons(&mut packet, &[]).unwrap();
            packet.extend_from_slice(&payload);
            exchange_frames(
                &mut Cursor::new(packet),
                &mut Vec::new(),
                &state,
                wire::APP_STREAM_V2,
                dims,
            )
        };

        // Strip before any Full frame must be rejected.
        let mut bad = Vec::new();
        wire::put(&mut bad, 1).unwrap();
        let base = wire::Frame {
            id: 7,
            width: 4,
            height: 4,
            dpi: 96,
            rgb: vec![10; 48],
        };
        wire::write_strip_update(&mut bad, &base, 1, 2).unwrap();
        assert!(send_v2(&mut dims, bad).is_err());

        // Full frame followed immediately by Strip before UI polls patches Full in place.
        let mut full_pkt = Vec::new();
        wire::put(&mut full_pkt, 1).unwrap();
        wire::write_update(&mut full_pkt, &base).unwrap();
        assert!(send_v2(&mut dims, full_pkt).unwrap());

        let mut patched = base.clone();
        patched.rgb[12..36].fill(77);
        let mut strip_pkt = Vec::new();
        wire::put(&mut strip_pkt, 1).unwrap();
        wire::write_strip_update(&mut strip_pkt, &patched, 1, 2).unwrap();
        assert!(send_v2(&mut dims, strip_pkt.clone()).unwrap());

        let Poll::Ready(Some(Update::List(snap))) = state.lock().unwrap().poll_update(&cx) else {
            panic!("expected initial list snapshot");
        };
        assert_eq!(snap.frames.len(), 1);
        assert_eq!(&snap.frames[0].rgb[0..12], &[10; 12]);
        assert_eq!(&snap.frames[0].rgb[12..36], &[77; 24]);
        assert!(state.lock().unwrap().poll_update(&cx).is_pending());

        // Subsequent Strip after UI consumed Full yields Update::Strips with only the 2 dirty rows.
        assert!(send_v2(&mut dims, strip_pkt).unwrap());
        let Poll::Ready(Some(Update::Strips(strips))) = state.lock().unwrap().poll_update(&cx)
        else {
            panic!("expected strip update");
        };
        assert_eq!(strips.len(), 1);
        let wire::FrameUpdate::Strip { y, rows, rgb, .. } = &strips[0] else {
            panic!("expected strip variant");
        };
        assert_eq!((*y, *rows, rgb.len()), (1, 2, 24));
    }

    #[test]
    fn focus_gated_capture_delivers_initial_frame_then_captures_only_active_windows() {
        let state = Arc::new(Mutex::new(State::default()));
        let mut dims = BTreeMap::new();
        let make_windows = || {
            let mut pkt = Vec::new();
            let list = vec![
                wire::AppWindow {
                    id: 10,
                    application: "msedge.exe".into(),
                    title: "Edge".into(),
                    width: 4,
                    height: 4,
                    dpi: 96,
                    direct: false,
                    ..Default::default()
                },
                wire::AppWindow {
                    id: 20,
                    application: "notepad.exe".into(),
                    title: "Notepad".into(),
                    width: 4,
                    height: 4,
                    dpi: 96,
                    direct: false,
                    ..Default::default()
                },
            ];
            wire::write_windows(&mut pkt, &list).unwrap();
            wire::write_desktop(&mut pkt, &list).unwrap();
            wire::write_geometry(&mut pkt, &list).unwrap();
            wire::write_icons(&mut pkt, &[]).unwrap();
            pkt
        };
        let step = |dims: &mut BTreeMap<u64, (u32, u32)>, frames: &[wire::Frame]| -> u32 {
            let mut input = make_windows();
            wire::put(&mut input, frames.len() as u32).unwrap();
            for f in frames {
                wire::write_update(&mut input, f).unwrap();
            }
            let mut reader = std::io::Cursor::new(input);
            let mut reply = Vec::new();
            exchange_frames(&mut reader, &mut reply, &state, wire::APP_STREAM_V2, dims).unwrap();
            let mut rr = std::io::Cursor::new(reply);
            let count = wire::count(&mut rr, wire::MAX_SHARED).unwrap();
            for _ in 0..count {
                let _ = wire::identity(&mut rr).unwrap();
            }
            wire::count(&mut rr, (1 << wire::MAX_SHARED) - 1).unwrap() as u32
        };

        // Enable both applications, but focus only window 10.
        let _ = step(&mut dims, &[]);
        {
            let mut st = state.lock().unwrap();
            st.snapshot(Some(("msedge.exe".into(), true)), vec![]).unwrap();
            st.snapshot(Some(("notepad.exe".into(), true)), vec![]).unwrap();
            st.set_active_windows(BTreeSet::from([10]));
        }

        // Before initial_sent, BOTH 10 and 20 request their initial frame (mask = 0b11 = 3).
        let f10 = wire::Frame { id: 10, width: 4, height: 4, dpi: 96, rgb: vec![1; 48] };
        let f20 = wire::Frame { id: 20, width: 4, height: 4, dpi: 96, rgb: vec![2; 48] };
        assert_eq!(step(&mut dims, &[f10.clone(), f20]), 0b11);

        // Once both delivered their initial frame, ONLY focused window 10 requests pixels (0b01).
        assert_eq!(step(&mut dims, &[f10]), 0b01);

        // When main Qemu-Lightning window takes focus (active_windows empty), neither requests pixels.
        state.lock().unwrap().set_active_windows(BTreeSet::new());
        assert_eq!(step(&mut dims, &[]), 0);

        // Focusing window 20 immediately requests pixels for window 20 only (0b10).
        state.lock().unwrap().set_active_windows(BTreeSet::from([20]));
        assert_eq!(step(&mut dims, &[]), 0b10);
    }

}
