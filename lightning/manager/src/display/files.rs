//! Module: lightning.manager.display.files
//! Purpose: Drop host files into the guest and drag guest files out of it.
//! Created: 2026-12-25
//! Architecture: Only paths pass here. The backend's transfer service copies the contents, and a
//! guest offer is honoured only while the user holds the button that started it.
use super::{engine::COORDINATES, Display};
use crate::{
    app::App,
    model::Request,
    transfers::wire,
    widgets::{report, UiResult},
};
use hextk::{
    accept_wayland_drop_enter,
    context::TaskId,
    gdk_drag::{GdkDragAction, GdkDragActions, GdkDropContext, GdkDropSelectionService},
    gdk_event::GdkEventPoint,
    gdk_window::GdkWindow,
    selection_data::{
        SelectionFormat, SelectionTarget, SelectionTargetEntry, SelectionTargetFlags,
        SharedTargetList,
    },
    widget::{WidgetState, WidgetDragContext, WidgetDragDataContext, WidgetDragDefaults},
    WaylandDndEvent,
};
use lightning_protocol::uri_list;
use std::{
    cell::RefCell,
    collections::VecDeque,
    future::Future,
    path::PathBuf,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
    time::Duration,
};

const URI_LIST: &str = "text/uri-list";
const PORTAL_FILE_TRANSFER: &str = "application/vnd.portal.filetransfer";
const GNOME_COPIED_FILES: &str = "x-special/gnome-copied-files";
const GNOME_ICON_LIST: &str = "x-special/gnome-icon-list";
/// Wayland `wl_data_device_manager::dnd_action` bit flags.
const WL_DND_COPY: u32 = 1 << 0;
#[cfg(test)]
const WL_DND_MOVE: u32 = 1 << 1;
/// A guest offer older than this belongs to a drag that already ended.
const OFFER_LIFETIME: Duration = Duration::from_secs(5);
const PRIMARY: u32 = 1;

struct WaylandDropListener {
    window: GdkWindow,
    id: u64,
    queue: Arc<WaylandEventQueue>,
}

impl Drop for WaylandDropListener {
    fn drop(&mut self) {
        self.window.disconnect_wayland_dnd_event(self.id);
        self.queue.close();
    }
}

struct WaylandQueueState {
    events: VecDeque<WaylandDndEvent>,
    waker: Option<Waker>,
    closed: bool,
}

struct WaylandEventQueue {
    state: Mutex<WaylandQueueState>,
}

impl WaylandEventQueue {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(WaylandQueueState {
                events: VecDeque::new(),
                waker: None,
                closed: false,
            }),
        })
    }

    fn push(&self, event: WaylandDndEvent) {
        let waker = if let Ok(mut state) = self.state.lock() {
            if state.closed {
                return;
            }
            // Coalesce consecutive motion events so stale cursor moves never delay Drop handling.
            if matches!(event, WaylandDndEvent::Motion { .. })
                && matches!(state.events.back(), Some(WaylandDndEvent::Motion { .. }))
            {
                if let Some(last) = state.events.back_mut() {
                    *last = event;
                }
            } else {
                state.events.push_back(event);
            }
            state.waker.take()
        } else {
            None
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    fn close(&self) {
        let waker = if let Ok(mut state) = self.state.lock() {
            state.closed = true;
            state.waker.take()
        } else {
            None
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    fn next(self: &Arc<Self>) -> NextWaylandEvent {
        NextWaylandEvent {
            queue: Arc::clone(self),
        }
    }
}

struct NextWaylandEvent {
    queue: Arc<WaylandEventQueue>,
}

impl Future for NextWaylandEvent {
    type Output = Option<WaylandDndEvent>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let Ok(mut state) = self.queue.state.lock() else {
            return Poll::Ready(None);
        };
        if let Some(event) = state.events.pop_front() {
            return Poll::Ready(Some(event));
        }
        if state.closed {
            return Poll::Ready(None);
        }
        state.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

struct ActiveWaylandDrop {
    context: GdkDropContext,
    service: GdkDropSelectionService,
    mime: String,
    action: GdkDragAction,
    accepted: bool,
    dropped: bool,
}

thread_local! {
    /// Files of the running drag. The desktop allows one drag at a time.
    static OUTGOING: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    /// Active widget drag context kept alive until HexTk emits `drag-end`.
    static ACTIVE_DRAG: RefCell<Option<WidgetDragContext>> = const { RefCell::new(None) };
    /// Active waiter for the current physical press only.
    static OFFER_WAIT: RefCell<Option<TaskId>> = const { RefCell::new(None) };
    /// Active Wayland incoming drop listener on the realized toplevel window.
    static WAYLAND_DROP: RefCell<Option<WaylandDropListener>> = const { RefCell::new(None) };
}

fn source_targets() -> UiResult<[SelectionTargetEntry; 2]> {
    Ok([
        SelectionTargetEntry::new(
            URI_LIST,
            SelectionTargetFlags::from_bits_retain(0),
            0,
        )?,
        SelectionTargetEntry::new(
            GNOME_COPIED_FILES,
            SelectionTargetFlags::from_bits_retain(0),
            1,
        )?,
    ])
}

fn drop_targets() -> UiResult<[SelectionTargetEntry; 4]> {
    Ok([
        SelectionTargetEntry::new(URI_LIST, SelectionTargetFlags::from_bits_retain(0), 0)?,
        SelectionTargetEntry::new(
            PORTAL_FILE_TRANSFER,
            SelectionTargetFlags::from_bits_retain(0),
            0,
        )?,
        SelectionTargetEntry::new(
            GNOME_COPIED_FILES,
            SelectionTargetFlags::from_bits_retain(0),
            0,
        )?,
        SelectionTargetEntry::new(
            GNOME_ICON_LIST,
            SelectionTargetFlags::from_bits_retain(0),
            0,
        )?,
    ])
}

/// HexTk's `WidgetDropTracker` rejects Wayland offers when any offered MIME contains whitespace
/// (such as Nautilus's `"text/plain; charset=utf-8"`). Our Wayland fallback listener activates
/// ONLY for those offers so it never races with `WidgetDropTracker` on standard GTK3/Qt drags.
fn needs_wayland_mime_workaround(mimes: &[String]) -> bool {
    mimes.iter().any(|mime| mime.chars().any(char::is_whitespace))
}

fn choose_drop_mime(mimes: &[String]) -> Option<String> {
    for preferred in [
        URI_LIST,
        PORTAL_FILE_TRANSFER,
        GNOME_COPIED_FILES,
        GNOME_ICON_LIST,
    ] {
        if mimes.iter().any(|mime| mime == preferred) {
            return Some(preferred.to_owned());
        }
    }
    None
}

// The guest can only acknowledge a copy. Advertising MOVE would allow a file
// manager to remove the source before the asynchronous host queue even runs.
fn supports_copy(actions: u32) -> bool {
    actions == 0 || actions & WL_DND_COPY != 0
}

fn parse_drop_payload(mime: &str, raw: &[u8]) -> Vec<PathBuf> {
    let text = String::from_utf8_lossy(raw);
    let mut paths = Vec::new();
    for (idx, line) in text.split('\n').enumerate() {
        let trimmed = line.trim_end_matches('\r').trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if idx == 0 && mime == GNOME_COPIED_FILES && matches!(trimmed, "copy" | "cut") {
            continue;
        }
        // GTK3 desktop icon lists append `\r<x>:<y>:<w>:<h>` after each URI.
        let uri_part = if mime == GNOME_ICON_LIST {
            trimmed.split('\r').next().unwrap_or(trimmed).trim()
        } else {
            trimmed
        };
        if let Some(path) = uri_list::parse_file_uri(uri_part) {
            paths.push(path);
        }
    }
    paths
}

fn extract_drop_paths(data: &hextk::selection_data::SelectionData, mime: &str) -> Vec<PathBuf> {
    if let Ok(uris) = data.uris() {
        let paths: Vec<_> = uris
            .iter()
            .filter_map(|uri| uri_list::parse_file_uri(uri))
            .collect();
        if !paths.is_empty() {
            return paths;
        }
    }
    data.data()
        .map(|raw| parse_drop_payload(mime, raw))
        .unwrap_or_default()
}

/// Each toplevel receives its own offers. Shared applications always use
/// their own client rectangle, even when the manager's Display tab is hidden.
#[derive(Clone)]
struct Destination {
    app: App,
    area: WidgetState,
    toplevel: WidgetState,
    shared: Option<(uuid::Uuid, u64)>,
}

impl Destination {
    fn display(app: &App, display: &Display) -> Self {
        Self {
            app: app.clone(), area: display.0.screen.area().widget(),
            toplevel: app.window().widget(), shared: None,
        }
    }

    fn deliver(&self, paths: Vec<PathBuf>, point: GdkEventPoint) -> bool {
        if paths.is_empty() || self.app.read(|s| s.remote) || !self.area.get_mapped() {
            return false;
        }
        let (id, window, x, y) = if let Some((vm, hwnd)) = self.shared {
            if self.app.seamless().machine() != Some(vm) { return false; }
            let r = self.area.allocation();
            let Some((x, y)) = crate::seamless::map_pointer((r.width, r.height), (point.x, point.y))
            else {
                return false;
            };
            (vm, Some(hwnd), u64::from(x), u64::from(y))
        } else {
            let display = self.app.display();
            display.0.screen.hover(point);
            let Some((x, y)) = display.0.screen.guest_position(point) else { return false };
            let Some(id) = display.machine() else { return false };
            let scale = |v: u32| u64::from(v) * wire::COORDINATE_MAX / u64::from(COORDINATES);
            (id, None, scale(x), scale(y))
        };
        self.app.request(Request::DropFiles { id, window, paths, x, y });
        true
    }

    fn hover(&self, point: GdkEventPoint) {
        if self.shared.is_none() { self.app.display().0.screen.hover(point); }
    }

    fn local(&self, x: f64, y: f64) -> Option<GdkEventPoint> {
        if !self.area.get_mapped() { return None; }
        let alloc = self.area.allocation();
        let (ax, ay) = self.toplevel
            .translate_coordinates(&self.area, x.round() as i32, y.round() as i32)
            .ok().flatten().unwrap_or((x.round() as i32 - alloc.x, y.round() as i32 - alloc.y));
        (ax >= 0 && ay >= 0 && ax < alloc.width && ay < alloc.height)
            .then_some(GdkEventPoint { x: ax.into(), y: ay.into() })
    }
}

pub(crate) fn connect_shared(app: &App, vm: uuid::Uuid, hwnd: u64,
    area: WidgetState, toplevel: WidgetState) -> UiResult {
    let target = Destination { app: app.clone(), area: area.clone(), toplevel, shared: Some((vm, hwnd)) };
    connect_incoming(&target)?;
    connect_outgoing(&area)?;
    let listener = RefCell::new(None);
    area.connect_mapping_changed(move |_| {
        listener.take();
        if target.area.get_mapped() {
            report((|| {
                register_widget(&target.area)?;
                if let Some(window) = target.toplevel.get_window() {
                    listener.replace(wayland_listener(target.clone(), window));
                }
                Ok(())
            })());
        }
    })?;
    Ok(())
}

fn clear_outgoing() {
    OUTGOING.with_borrow_mut(Vec::clear);
    ACTIVE_DRAG.replace(None);
}

pub fn register_drop_target(display: &Display) -> UiResult {
    let Some(app) = display.0.app.borrow().clone() else {
        return Ok(());
    };
    register_widget(&display.0.screen.area().widget())?;
    let Some(window) = app.window().widget().get_window() else {
        return Ok(());
    };
    let already = WAYLAND_DROP.with_borrow(|slot| {
        slot.as_ref()
            .is_some_and(|listener| listener.window.native_window() == window.native_window())
    });
    if already {
        return Ok(());
    }
    WAYLAND_DROP.replace(wayland_listener(Destination::display(&app, display), window));
    Ok(())
}

fn register_widget(widget: &WidgetState) -> UiResult {
    // Register the display canvas as a HexTk drop destination with MOTION + HIGHLIGHT defaults.
    // Deliberately omit DROP because HexTk's drop_dest_drop calls current_event_runtime(), which is
    // None inside Wayland's async WidgetDropTracker task; connect_drag_drop handles Drop directly.
    let defaults = WidgetDragDefaults::new(
        WidgetDragDefaults::MOTION.bits() | WidgetDragDefaults::HIGHLIGHT.bits(),
    )?;
    widget.drag_dest_set(
        defaults,
        Some(&drop_targets()?),
        GdkDragActions::new([GdkDragAction::Copy]),
    )?;
    Ok(())
}

fn wayland_listener(target: Destination, window: GdkWindow) -> Option<WaylandDropListener> {
    // Also attach a Wayland fallback listener that activates ONLY when offered MIMEs contain
    // spaces (where HexTk's WidgetDropTracker drops the offer in gdk_values.rs), such as Nautilus.
    let queue = WaylandEventQueue::new();
    let push = Arc::clone(&queue);
    if let Some(id) = window.connect_wayland_dnd_event(move |event| {
        if matches!(
            event,
            WaylandDndEvent::Enter { .. }
                | WaylandDndEvent::Motion { .. }
                | WaylandDndEvent::Drop { .. }
                | WaylandDndEvent::Leave { .. }
        ) {
            push.push(event);
        }
    }) {
        eprintln!(
            "Qemu DnD: registered Wayland fallback listener {id} on window {}",
            window.native_window().id()
        );
        let win_drop = window.clone();
        let rx_queue = queue.clone();
        target.app.clone().context().spawn_local(async move {
            let mut active = None;
            while let Some(event) = rx_queue.next().await {
                handle_wayland_drop_event(&target, &win_drop, &mut active, event).await;
            }
        });
        return Some(WaylandDropListener { window, id, queue });
    }
    None
}

async fn handle_wayland_drop_event(
    target: &Destination,
    window: &GdkWindow,
    active: &mut Option<ActiveWaylandDrop>,
    event: WaylandDndEvent,
) {
    match event {
        WaylandDndEvent::Enter {
            serial,
            x,
            y,
            mimes,
            source_actions,
            selected_action,
            ..
        } => {
            *active = None;
            if !needs_wayland_mime_workaround(&mimes) {
                return;
            }
            let mime = choose_drop_mime(&mimes);
            eprintln!(
                "Qemu DnD: fallback enter serial={serial} pos=({x:.1},{y:.1}) actions={source_actions:#x}/{selected_action:#x} mimes={mimes:?} chosen={mime:?}"
            );
            let Some(mime) = mime else {
                return;
            };
            let (context, service) = match accept_wayland_drop_enter(
                window,
                serial,
                std::slice::from_ref(&mime),
                source_actions,
                selected_action,
            )
            .await
            {
                Ok(pair) => pair,
                Err(error) => {
                    eprintln!("Qemu DnD: accept_wayland_drop_enter failed: {error}");
                    return;
                }
            };
            let action = GdkDragAction::Copy;
            if !supports_copy(if source_actions == 0 { selected_action } else { source_actions }) {
                let _ = context.drag_status(None, 0).await;
                return;
            }
            context.set_wayland_position(x, y);
            let accepted = if let Some(local) = target.local(x, y) {
                target.hover(local);
                context.set_wayland_accepted_mime(Some(&mime));
                if let Err(error) = context.drag_status(Some(action), 0).await {
                    eprintln!("Qemu DnD: enter drag_status(Some({action:?})) failed: {error}");
                }
                true
            } else {
                context.set_wayland_accepted_mime(None);
                if let Err(error) = context.drag_status(None, 0).await {
                    eprintln!("Qemu DnD: enter drag_status(None) failed: {error}");
                }
                false
            };
            *active = Some(ActiveWaylandDrop {
                context,
                service,
                mime,
                action,
                accepted,
                dropped: false,
            });
        }
        WaylandDndEvent::Motion { time_ms, x, y, .. } => {
            let Some(drop) = active.as_mut() else {
                return;
            };
            if drop.context.observe_wayland_event(&event).ok().flatten().is_none() {
                return;
            }
            if let Some(local) = target.local(x, y) {
                target.hover(local);
                if !drop.accepted {
                    drop.accepted = true;
                    drop.context.set_wayland_accepted_mime(Some(&drop.mime));
                    if let Err(error) = drop.context.drag_status(Some(drop.action), time_ms).await {
                        eprintln!("Qemu DnD: motion drag_status(Some) failed: {error}");
                    }
                }
            } else if drop.accepted {
                drop.accepted = false;
                drop.context.set_wayland_accepted_mime(None);
                if let Err(error) = drop.context.drag_status(None, time_ms).await {
                    eprintln!("Qemu DnD: motion drag_status(None) failed: {error}");
                }
            }
        }
        WaylandDndEvent::Drop { .. } => {
            let Some(mut drop) = active.take() else {
                return;
            };
            drop.dropped = true;
            let obs = match drop.context.observe_wayland_event(&event) {
                Ok(Some(obs)) => obs,
                other => {
                    eprintln!("Qemu DnD: drop observe_wayland_event returned {other:?}");
                    return;
                }
            };
            let mut ok = false;
            let pos = drop.context.wayland_position();
            let local = pos.and_then(|(x, y)| target.local(x, y));
            eprintln!(
                "Qemu DnD: drop pos={pos:?} local={local:?} mime={} accepted={}",
                drop.mime, drop.accepted
            );
            if let Some(local) = local {
                match SelectionTarget::new(&drop.mime) {
                    Ok(selection) => match drop.service.request(&drop.context, selection, obs.time).await {
                        Ok(Some(data)) => {
                            let raw_len = data.data().map_or(0, <[u8]>::len);
                            let paths = extract_drop_paths(&data, &drop.mime);
                            eprintln!(
                                "Qemu DnD: received {raw_len} bytes -> {} path(s)",
                                paths.len()
                            );
                            ok = target.deliver(paths, local);
                            eprintln!("Qemu DnD: deliver_paths ok={ok}");
                        }
                        Ok(None) => eprintln!("Qemu DnD: service.request returned Ok(None)"),
                        Err(error) => eprintln!("Qemu DnD: service.request failed: {error}"),
                    },
                    Err(error) => eprintln!("Qemu DnD: SelectionTarget failed: {error}"),
                }
            }
            if let Err(error) = drop.context.drop_finish(ok, obs.time).await {
                eprintln!("Qemu DnD: drop_finish({ok}) failed: {error}");
            }
        }
        WaylandDndEvent::Leave { .. } => {
            if let Some(drop) = active.as_ref() {
                if !drop.dropped {
                    eprintln!("Qemu DnD: leave (not dropped)");
                    let _ = drop.context.observe_wayland_event(&event);
                    *active = None;
                }
            }
        }
        _ => {}
    }
}

fn connect_incoming(target: &Destination) -> UiResult {
    let widget = &target.area;
    let hover = target.clone();
    widget.connect_drag_motion(false, move |motion| {
        hover.hover(motion.position);
        false
    })?;
    let destination = target.clone();
    widget.connect_drag_drop(false, move |drop_ev| {
        let WidgetDragDataContext::Destination(ctx) = drop_ev.context.clone() else {
            return false;
        };
        let Some(service) = drop_ev.widget.drop_selection_service(&ctx) else {
            eprintln!("Qemu DnD: drag_drop missing selection service");
            return false;
        };
        let Ok(Some(entry)) = drop_ev.widget.drop_dest_find_target(&ctx, None) else {
            eprintln!("Qemu DnD: drag_drop found no matching target");
            return false;
        };
        let position = drop_ev.position;
        let time = drop_ev.time;
        let mime = entry.target.name().to_owned();
        let context = destination.app.context();
        let target = destination.clone();
        context.spawn_local(async move {
            let mut ok = false;
            match service.request(&ctx, entry.target, time).await {
                Ok(Some(data)) => {
                    let paths = extract_drop_paths(&data, &mime);
                    let count = paths.len();
                    ok = target.deliver(paths, position);
                    eprintln!(
                        "Qemu DnD: widget drag_drop pos=({:.1},{:.1}) mime={mime} count={count} requested={ok}",
                        position.x, position.y
                    );
                }
                Ok(None) => eprintln!("Qemu DnD: widget drag_drop service.request returned None"),
                Err(error) => eprintln!("Qemu DnD: widget drag_drop service.request failed: {error}"),
            }
            if let Err(error) = ctx.finish(&service, ok, false, time).await {
                eprintln!("Qemu DnD: widget drag_drop finish({ok}) failed: {error}");
            }
        });
        true
    })?;
    let target = target.clone();
    widget.connect_drag_data_received(false, move |received| {
        let paths = received
            .data()
            .ok()
            .map(|data| {
                let mime = data
                    .data_type()
                    .map(|t| t.name().to_owned())
                    .unwrap_or_else(|| URI_LIST.to_owned());
                extract_drop_paths(&data, &mime)
            })
            .unwrap_or_default();
        let count = paths.len();
        let ok = target.deliver(paths, received.event.position);
        eprintln!(
            "Qemu DnD: widget drag_data_received pos=({:.1},{:.1}) count={count} requested={ok}",
            received.event.position.x, received.event.position.y
        );
    })?;
    Ok(())
}

fn connect_outgoing(widget: &WidgetState) -> UiResult {
    widget.connect_drag_data_get(|request| {
        let list = OUTGOING.with_borrow(|paths| uri_list::format_uri_list(paths));
        report((|| {
            let mut data = request.data()?;
            let want_gnome = request.info == 1 || data.target().name() == GNOME_COPIED_FILES;
            let uri_text = list.as_deref().unwrap_or_default();
            if want_gnome {
                let kind = SelectionTarget::new(GNOME_COPIED_FILES)?;
                let mut payload = String::from("copy\n");
                payload.push_str(uri_text.trim_end_matches(&['\r', '\n'][..]));
                data.set(kind, SelectionFormat::Bits8, payload.as_bytes());
            } else {
                let kind = SelectionTarget::new(URI_LIST)?;
                data.set(kind, SelectionFormat::Bits8, uri_text.as_bytes());
            }
            request.set_data(data)?;
            Ok(())
        })());
    })?;
    widget.connect_drag_end(|_| clear_outgoing())?;
    Ok(())
}

pub fn connect(display: &Display, app: &App) -> UiResult {
    register_drop_target(display)?;
    connect_incoming(&Destination::display(app, display))?;
    connect_outgoing(&display.0.screen.area().widget())
}

/// Subscribe for this press only. A release cancels even an already queued wake.
pub fn set_armed(display: &Display, state: Arc<crate::drag::State>, held: bool) {
    state.set_gesture(held, true);
    let Some(app) = display.0.app.borrow().clone() else { return };
    if let Some(task) = OFFER_WAIT.replace(None) {
        app.context().cancel(task);
    }
    if !held {
        return;
    }
    let weak = std::rc::Rc::downgrade(&display.0);
    let task = app.context().spawn_local(async move {
        let result = std::future::poll_fn(|cx| state.poll_outgoing(cx)).await;
        OFFER_WAIT.replace(None);
        if let (Some((when, paths)), Some(inner)) = (result, weak.upgrade()) {
            if when.elapsed() <= OFFER_LIFETIME {
                offer(&Display(inner), paths);
            }
        }
    });
    OFFER_WAIT.replace(Some(task));
}

/// Arm guest-to-host file drags from a seamless shared application window.
pub(crate) fn set_armed_shared(
    app: &App,
    vm: uuid::Uuid,
    widget: WidgetState,
    held: bool,
    position: std::rc::Rc<dyn Fn() -> Option<GdkEventPoint>>,
    release: std::rc::Rc<dyn Fn()>,
) {
    let Some(state) = app.display().drag_state_for(vm) else {
        return;
    };
    state.set_gesture(held, true);
    if let Some(task) = OFFER_WAIT.replace(None) {
        app.context().cancel(task);
    }
    if !held {
        return;
    }
    let app_clone = app.clone();
    let task = app.context().spawn_local(async move {
        let result = std::future::poll_fn(|cx| state.poll_outgoing(cx)).await;
        OFFER_WAIT.replace(None);
        if let Some((when, paths)) = result {
            if when.elapsed() <= OFFER_LIFETIME {
                if let Some(pos) = position() {
                    start_host_drag(&app_clone, widget, pos, paths, release);
                }
            }
        }
    });
    OFFER_WAIT.replace(Some(task));
}

fn start_host_drag(
    app: &App,
    widget: WidgetState,
    position: GdkEventPoint,
    paths: Vec<PathBuf>,
    release: std::rc::Rc<dyn Fn()>,
) {
    let busy = OUTGOING.with_borrow(|files| !files.is_empty());
    if busy || paths.is_empty() {
        return;
    }
    OUTGOING.set(paths);
    release();

    app.context().spawn_local(async move {
        let begun: UiResult<WidgetDragContext> = async {
            let list = SharedTargetList::new(&source_targets()?);
            let ctx = widget
                .drag_begin_with_coordinates(
                    Some(&list),
                    GdkDragActions::new([GdkDragAction::Copy]),
                    PRIMARY,
                    None,
                    position.x as i32,
                    position.y as i32,
                )
                .await?;
            Ok(ctx)
        }
        .await;

        match begun {
            Ok(ctx) => {
                eprintln!("Qemu DnD: guest file drag started");
                ACTIVE_DRAG.replace(Some(ctx));
            }
            Err(error) => {
                clear_outgoing();
                report(Err(error));
            }
        }
    });
}

/// Continue the guest's drag as a host drag of real files.
pub fn offer(display: &Display, paths: Vec<PathBuf>) {
    let Some(position) = display.0.screen.dragging() else {
        return;
    };
    let Some(app) = display.0.app.borrow().clone() else {
        return;
    };
    let screen = display.0.screen.clone();
    start_host_drag(
        &app,
        display.0.screen.area().widget(),
        position,
        paths,
        std::rc::Rc::new(move || screen.release_primary()),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chooses_mime_and_action_for_gtk3_ding_and_nautilus_offers() {
        // Ubuntu GTK3 Desktop Icons NG (DING) offer list
        let ding = vec![
            "x-special/ding-icon-list".to_owned(),
            "x-special/gnome-icon-list".to_owned(),
            "text/uri-list".to_owned(),
        ];
        assert_eq!(choose_drop_mime(&ding).as_deref(), Some("text/uri-list"));
        assert!(!needs_wayland_mime_workaround(&ding));

        // Nautilus offer list containing spaces in text/plain MIME
        let nautilus = vec![
            "text/plain; charset=utf-8".to_owned(),
            "application/vnd.portal.filetransfer".to_owned(),
        ];
        assert_eq!(
            choose_drop_mime(&nautilus).as_deref(),
            Some("application/vnd.portal.filetransfer")
        );
        assert!(needs_wayland_mime_workaround(&nautilus));

        // GTK3 icon-list-only fallback
        let icon_only = vec!["x-special/gnome-icon-list".to_owned()];
        assert_eq!(
            choose_drop_mime(&icon_only).as_deref(),
            Some("x-special/gnome-icon-list")
        );

        assert!(supports_copy(0));
        assert!(supports_copy(WL_DND_COPY | WL_DND_MOVE));
        assert!(!supports_copy(WL_DND_MOVE));
    }

    #[test]
    fn parses_gtk3_icon_list_and_copied_files_payloads() {
        let icon_list = b"file:///home/x/Desktop/My%20Folder\r10:20:64:64\r\n";
        assert_eq!(
            parse_drop_payload(GNOME_ICON_LIST, icon_list),
            vec![PathBuf::from("/home/x/Desktop/My Folder")]
        );

        let copied = b"copy\nfile:///home/x/Docs/Test\n";
        assert_eq!(
            parse_drop_payload(GNOME_COPIED_FILES, copied),
            vec![PathBuf::from("/home/x/Docs/Test")]
        );

        let uri_list = b"file:///home/x/Desktop/FolderA\r\nfile:///home/x/Desktop/FolderB\r\n";
        assert_eq!(
            parse_drop_payload(URI_LIST, uri_list),
            vec![
                PathBuf::from("/home/x/Desktop/FolderA"),
                PathBuf::from("/home/x/Desktop/FolderB"),
            ]
        );
    }
}
