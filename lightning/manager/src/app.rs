//! Module: lightning.manager.app
//! Purpose: Connect the window, the backend session and the display of the selected machine.
//! Created: 2026-12-25
//! Architecture: One cheap handle shared by every callback. Handlers change State and ask for a
//! render; rendering always happens later on the main loop, never inside a widget's own signal.
use crate::{
    corners::Method,
    display::Display,
    i18n::tr,
    icons,
    modal::Layer,
    model::{self, Action, Machine, Reply, Request, View},
    seamless::Seamless,
    session::{Origin, Session},
    shortcut::{self, Shortcut},
    sky::Sky,
    state::{snapshot_names, Power, State, Tab, UsbList},
    widgets::{report, StyleSource, UiResult},
    window::Shell,
    worker::{Command, Remote},
};
use hextk::{
    application::ApplicationRuntime,
    context::{MainContext, MainLoop},
    overlay::{Overlay, OverlayChildId},
    widget::WidgetState,
    widget_object::OwnedWidget,
    window::Window,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};
use uuid::Uuid;

const POLL_MS: u64 = 40;
const REFRESH: Duration = Duration::from_secs(4);
const APPLICATIONS_IDLE: Duration = Duration::from_millis(250);
/// Backend notices that explain a next step instead of only confirming one.
const GUEST_NOTICES: [&str; 4] = [
    "Guest tools CD attached",
    "Guest tools CD ready for startup",
    "Guest setup CD attached",
    "Guest setup CD ready for startup",
];

#[derive(Clone)]
pub struct App(Rc<Inner>);

struct Inner {
    context: MainContext,
    main_loop: MainLoop,
    window: Window,
    overlay: Overlay,
    main_child: RefCell<Option<(OverlayChildId, WidgetState)>>,
    shell: RefCell<Option<Shell>>,
    session: RefCell<Session>,
    state: RefCell<State>,
    display: Display,
    sky: Rc<Sky>,
    seamless: Seamless,
    layers: RefCell<Vec<Layer>>,
    serial: Cell<u64>,
    close_requested: Cell<Option<Instant>>,
    rendering: Cell<bool>,
    closing: Cell<bool>,
    close_confirm: Cell<Option<u64>>,
    fullscreen: Cell<bool>,
    capturing_shortcut: Cell<Option<(u64, shortcut::Binding)>>,
    sidebar_width: Cell<Option<i32>>,
    volume: Cell<Option<(Uuid, u8, Instant)>>,
    refreshed: Cell<Instant>,
    applications: Cell<Instant>,
}

/// What `main` prepares before the interface starts.
pub struct Parts {
    pub corners: Method,
    pub runtime: ApplicationRuntime,
    pub styles: StyleSource,
    pub overlay: Overlay,
    pub session: Session,
    pub display: Display,
}

impl App {
    pub fn new(parts: Parts) -> Self {
        let now = Instant::now();
        Self(Rc::new(Inner {
            context: parts.runtime.context(),
            main_loop: parts.runtime.main_loop(),
            seamless: Seamless::new(&parts.runtime, Some(&parts.styles.window)),
            sky: Sky::new(&parts.styles, parts.corners),
            window: parts.styles.window,
            overlay: parts.overlay,
            main_child: RefCell::new(None),
            shell: RefCell::new(None),
            session: RefCell::new(parts.session),
            state: RefCell::default(),
            display: parts.display,
            layers: RefCell::default(),
            serial: Cell::new(0),
            close_requested: Cell::new(None),
            rendering: Cell::new(false),
            closing: Cell::new(false),
            close_confirm: Cell::new(None),
            fullscreen: Cell::new(false),
            capturing_shortcut: Cell::new(None),
            sidebar_width: Cell::new(None),
            volume: Cell::new(None),
            refreshed: Cell::new(now),
            applications: Cell::new(now),
        }))
    }

    /// Build the window's content, connect to the local workspace and start polling it.
    pub fn start(&self, machine: Option<Uuid>) -> UiResult {
        self.0.seamless.attach(self);
        self.rebuild()?;
        self.command(Command::Connect(None));

        if let Some(id) = machine {
            let mut state = self.0.state.borrow_mut();
            state.selected = Some(id);
            state.attach(id);
            drop(state);
            self.command(Command::Run(Request::Action {
                id,
                action: Action::Start,
            }));
        }
        let app = self.clone();
        self.0.main_loop.timeout_add(POLL_MS, move || app.tick())?;
        Ok(())
    }

    pub fn window(&self) -> &Window {
        &self.0.window
    }

    pub fn sky(&self) -> &Rc<Sky> {
        &self.0.sky
    }

    pub fn context(&self) -> &MainContext {
        &self.0.context
    }

    pub fn main_loop(&self) -> &MainLoop {
        &self.0.main_loop
    }

    pub fn overlay(&self) -> &Overlay {
        &self.0.overlay
    }

    pub fn set_main_content(&self, body: &OwnedWidget) -> UiResult {
        if let Some((old_id, _)) = self.0.main_child.borrow_mut().take() {
            self.0.overlay.remove(old_id)?.widget_state().destroy();
        }
        let id = self.0.overlay.add(body)?;
        *self.0.main_child.borrow_mut() = Some((id, body.widget_state()));
        Ok(())
    }

    pub fn main_content(&self) -> Option<WidgetState> {
        self.0
            .main_child
            .borrow()
            .as_ref()
            .map(|(_, widget)| widget.clone())
    }

    pub fn display(&self) -> &Display {
        &self.0.display
    }

    pub fn seamless(&self) -> &Seamless {
        &self.0.seamless
    }

    pub fn read<T>(&self, view: impl FnOnce(&State) -> T) -> T {
        view(&self.0.state.borrow())
    }

    pub fn current(&self) -> Option<View> {
        self.read(|state| state.current().cloned())
    }

    /// Change the state and render once afterwards.
    pub fn update(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.0.state.borrow_mut());
        self.render_later();
    }

    /// Record a pending state change whose widget already updated itself in place.
    pub fn update_quiet(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.0.state.borrow_mut());
    }

    pub fn render_later(&self) {
        if self.0.rendering.replace(true) {
            return;
        }
        let app = self.clone();
        self.0.context.post(move || {
            app.0.rendering.set(false);
            app.synchronize_display();

            if let Some(shell) = app.0.shell.borrow().as_ref() {
                report(shell.render(&app));
            }
        });
    }

    pub fn sidebar_width(&self) -> Option<i32> {
        self.0.sidebar_width.get()
    }

    pub fn set_sidebar_width(&self, width: i32) {
        self.0.sidebar_width.set(Some(width));
    }

    /// Replace the whole content, for the first showing and after a language change.
    pub fn rebuild(&self) -> UiResult {
        self.0.shell.borrow_mut().take();
        let shell = Shell::build(self)?;
        *self.0.shell.borrow_mut() = Some(shell);
        if self.0.window.widget().get_realized() {
            self.0.display.refresh_drop_target()?;
        }
        self.render_later();
        Ok(())
    }

    pub fn next_serial(&self) -> u64 {
        let serial = self.0.serial.get() + 1;
        self.0.serial.set(serial);
        serial
    }

    pub fn push_layer(&self, layer: Layer) {
        self.0.layers.borrow_mut().push(layer);
    }

    pub fn take_layer(&self, serial: u64) -> Option<Layer> {
        if self
            .0
            .capturing_shortcut
            .get()
            .is_some_and(|(id, _)| id == serial)
        {
            self.0.capturing_shortcut.set(None);
        }
        if self.0.close_confirm.get() == Some(serial) {
            self.0.close_confirm.set(None);
        }
        let mut layers = self.0.layers.borrow_mut();
        let index = layers.iter().position(|layer| layer.serial() == serial)?;
        Some(layers.remove(index))
    }

    pub fn top_layer<T>(&self, view: impl FnOnce(&Layer) -> T) -> Option<T> {
        self.0.layers.borrow().last().map(view)
    }

    /// Keep Tab inside the open dialog.
    pub fn trap_focus(&self, layer: Option<&WidgetState>) -> UiResult {
        let overlay = self.0.overlay.widget();

        match layer {
            Some(layer) => overlay.set_focus_chain(std::slice::from_ref(layer))?,
            None => overlay.unset_focus_chain(),
        }
        Ok(())
    }

    /// Coalesce slider motion. Send the last value before another edit or VM start.
    pub fn queue_volume(&self, id: Uuid, value: u8) {
        if self.0.volume.get().is_some_and(|(other, ..)| other != id) {
            self.flush_volume();
        }
        self.0.volume.set(Some((id, value, Instant::now())));
    }

    fn flush_volume(&self) {
        if let Some((id, value, _)) = self.0.volume.take() {
            self.command(Command::Run(Request::SetHardware {
                id,
                setting: model::HardwareChange::Audio(model::AudioChange::Volume(value)),
            }));
        }
    }

    pub fn request(&self, request: Request) {
        if self.0.closing.get() {
            return;
        }
        if !matches!(request, Request::List | Request::Applications { .. }) {
            self.flush_volume();
        }
        // Keep the display, input and ordinary power menu usable during
        // shutdown. The agent's synchronous shutdown API remains unchanged.
        let request = match request {
            Request::Action { id, action: Action::Shutdown } => Request::BeginShutdown(Some(id)),
            Request::Action { action: Action::Start, .. } => {
                self.0.close_requested.set(None);
                request
            }
            _ => request,
        };
        self.command(Command::Run(request));
    }

    fn command(&self, command: Command) {
        let sent = self.0.session.borrow_mut().send(command);

        if sent.is_err() {
            self.worker_stopped();
        }
    }

    fn worker_stopped(&self) {
        self.0.close_requested.set(None);
        self.0.closing.set(false);
        self.error("The management worker has stopped.");
    }

    pub fn action(&self, action: Action) {
        if let Some(view) = self.current() {
            self.request(Request::Action {
                id: view.machine.id,
                action,
            });
        }
    }

    /// The main control button: start (or attach to an already-running owned-user VM), pause or resume.
    pub fn toggle_power(&self) {
        let Some((view, shown)) = self.read(|state| {
            let view = state.current()?.clone();
            let shown = state.power_of(&view);
            Some((view, shown))
        }) else {
            return;
        };
        if !view.user_owned {
            self.error(tr("This virtual machine belongs to another user."));
            return;
        }
        if shown == Power::Off && Power::of(&view) != Power::Off {
            self.update(|state| state.attach(view.machine.id));
            return;
        }
        self.action(match shown {
            Power::Off => Action::Start,
            Power::Paused => Action::Resume,
            Power::Running | Power::Busy | Power::Stopping => Action::Pause,
        });
    }

    pub fn change_workspace(&self, remote: Option<Remote>) {
        self.flush_volume();
        let is_remote = remote.is_some();
        self.0.display.stop();
        self.0.seamless.close();
        self.update(|state| {
            state.remote = is_remote;
            state.views.clear();
            state.attached.clear();
            state.selected = None;
        });
        self.command(Command::Connect(remote));
    }

    /// Save an edited machine and leave any failure to the common error dialog.
    pub fn save(&self, machine: Machine) {
        self.request(Request::Save(machine));
    }

    /// Keep one display connection, to the selected machine, while this window is attached to it.
    fn synchronize_display(&self) {
        let wanted = self.read(|state| {
            state
                .current()
                .filter(|view| state.power_of(view).on())
                .map(|view| view.machine.id)
        });

        if self.0.display.machine() == wanted {
            return;
        }
        match wanted {
            Some(id) => {
                self.0.display.expect(id);
                self.request(Request::Console(id));
            }
            None => {
                self.0.display.release_input();
                self.0.display.stop();
            }
        }
    }

    pub fn reconnect_display(&self) {
        if let Some(view) = self.current() {
            if view.user_owned && Power::of(&view) != Power::Off {
                self.0.state.borrow_mut().attach(view.machine.id);
            }
        }
        self.0.display.stop();
        self.render_later();
    }

    fn tick(&self) -> bool {
        if let Some(shell) = self.0.shell.borrow().as_ref() {
            report(shell.tick(self));
        }
        if self.0.volume.get().is_some_and(|(_, _, at)| at.elapsed().as_millis() >= 280) {
            self.flush_volume();
        }
        loop {
            let reply = self.0.session.borrow_mut().poll();
            let Some((origin, response)) = reply else {
                break;
            };
            match response {
                Ok(reply) => {
                    if self.replied(origin, reply) {
                        return false;
                    }
                }
                Err(message) => self.failed(origin, &message),
            }
        }
        let advanced = self.0.session.borrow_mut().advance();

        if advanced.is_err() {
            self.worker_stopped();
        }
        self.poll_backend();
        true
    }

    /// Flush queued seamless window input or fetch the next frame immediately when idle.
    pub(crate) fn flush_applications(&self) {
        if self.0.closing.get() {
            return;
        }
        let ready = {
            let session = self.0.session.borrow();
            session.connected && session.idle()
        };
        if !ready {
            return;
        }
        if let Some(request) = self.0.seamless.next_request() {
            self.0.applications.set(Instant::now());
            self.request(request);
        }
    }

    /// Repeated questions wait until nothing the user asked for is pending.
    fn poll_backend(&self) {
        let ready = {
            let session = self.0.session.borrow();
            session.connected && session.idle()
        };

        if !ready || self.0.closing.get() {
            return;
        }
        let refresh = if self.0.close_requested.get().is_some() {
            Duration::from_millis(500)
        } else {
            REFRESH
        };
        if self.0.refreshed.get().elapsed() >= refresh {
            self.0.refreshed.set(Instant::now());
            self.request(Request::List);
        } else if self.0.seamless.has_pending_input() || (self.0.applications.get().elapsed() >= APPLICATIONS_IDLE && !self.0.seamless.listening()) {
            self.0.applications.set(Instant::now());

            if let Some(request) = self.0.seamless.next_request() {
                self.request(request);
            }
        }
    }

    /// Returns true when the window is closing and polling must end.
    fn replied(&self, origin: Origin, reply: Reply) -> bool {
        match reply {
            Reply::Closed => {
                self.finish();
                return true;
            }
            Reply::Machines(views) => self.machines(views),
            Reply::OpenedMachine(machine) => {
                let app = self.clone();
                self.edit(&machine, false, move |machine, _| app.save(machine));
            }
            Reply::GuestPackageChoices { id, packages, selected } => {
                if self.current().is_some_and(|view| view.machine.id == id) {
                    let choices = packages.into_iter().map(|p| {
                        (p.id, format!("{} · {} {}", p.label, p.os, p.arch))
                    }).collect();
                    report(self.choose_packages(id, choices, selected));
                }
            }
            Reply::GuestPackageNotice(message) => {
                self.request(Request::List);
                match message.split_once("\n\n") {
                    Some((heading, body)) => self.notice(heading, body),
                    None => self.text("Guest drivers and prerequisites", &message, None),
                }
            }
            Reply::Applications { id, data, live } => {
                if self.0.seamless.update(id, data) {
                    self.render_later();
                }
                let app = self.clone();
                self.0.seamless.listen(id, live, move || app.render_later());
            }
            Reply::UsbDevices {
                sharing,
                machine,
                devices,
                reserved,
                ..
            } => self.update(|state| {
                if state.selected == Some(machine.id) {
                    if !state.usb_pending.is_empty() {
                        state.usb_pending.clear();
                        state.usb_art_revision = state.usb_art_revision.wrapping_add(1);
                    }
                    state.usb = Some(UsbList {
                        sharing,
                        machine,
                        devices,
                        reserved,
                    });
                }
            }),
            Reply::Transfers { id, enabled, connected, managed_elsewhere, received, queued } => {
                if self.current().is_some_and(|view| view.machine.id == id) {
                    use crate::i18n::tr;
                    if managed_elsewhere {
                        self.notice("Transfer status", tr("Guest tools are managed by the Qemu-Lightning window that started this VM."));
                        return false;
                    }
                    let status = if !enabled { tr("Guest Tools are disabled.") }
                        else if connected { tr("Connected") } else { tr("Disconnected") };
                    self.notice("Transfer status", &format!("{status}\n{}: {queued}\n{}: {}",
                        tr("Queued"), tr("Received"), received.len()));
                }
            }
            Reply::Done(message) => self.done(origin, &message),
            Reply::Text(text) => match origin {
                Origin::Snapshots(id) => self.update(|state| {
                    if state.selected == Some(id) {
                        state.snapshots = Some(snapshot_names(&text));
                    }
                }),
                _ => self.text("Workspace details", &text, None),
            },
            Reply::Console(path) => self.0.display.connect_vnc(&path),
            Reply::AcceleratedConsole(path) => self.0.display.connect_viewer(&path),
        }
        false
    }

    fn machines(&self, views: Vec<View>) {
        // A guest can ignore ACPI. Stop waiting quietly instead of forcing an
        // exit or unexpectedly closing the window on a much later shutdown.
        if let Some(started) = self.0.close_requested.get() {
            if started.elapsed().as_secs() >= model::SHUTDOWN_GRACE_SECONDS {
                self.0.close_requested.set(None);
            } else if !views.iter().any(|v| v.owned && Power::of(v) != Power::Off) {
                self.finish_close();
                return;
            }
        }
        if let Some(id) = self.0.seamless.machine() {
            if !views.iter().any(|v| v.machine.id == id && v.owned
                && v.machine.file_transfers && Power::of(v) != Power::Off) {
                self.0.seamless.close();
            }
        }
        let unchanged = self.read(|state| {
            state.views.len() == views.len()
                && state.views.iter().zip(&views).all(|(old, new)| {
                    old.machine == new.machine
                        && old.muted == new.muted
                        && old.state == new.state
                        && old.details == new.details
                        && old.owned == new.owned
                        && old.user_owned == new.user_owned
                })
        });

        if !unchanged {
            self.update(|state| {
                if state.replace(views) {
                    state.tab = Tab::Display;
                }
            });
        }
    }

    fn done(&self, origin: Origin, message: &str) {
        if let Some((heading, body)) = message.split_once("\n\n") {
            if GUEST_NOTICES.contains(&heading) {
                self.notice(heading, body);
            }
        }
        if matches!(origin, Origin::ClosingGuests) {
            self.0.close_requested.set(Some(Instant::now()));
        }
        // Lists on the open page may have changed with this operation.
        // Keep the current USB list visible while refreshing in place so the
        // page does not flash to a blank "Loading devices…" screen.
        let refresh_usb = self.read(|state| {
            (state.tab == Tab::Usb && state.usb.is_some())
                .then_some(state.selected)
                .flatten()
        });
        self.update(|state| {
            state.snapshots = None;
            if refresh_usb.is_none() {
                state.usb = None;
                state.usb_pending.clear();
            }
        });
        if let Some(id) = refresh_usb {
            self.request(Request::UsbDevices(id));
        }
        self.request(Request::List);
    }

    fn failed(&self, origin: Origin, message: &str) {
        match origin {
            Origin::Close | Origin::ClosingGuests => {
                self.0.close_requested.set(None);
                self.0.closing.set(false);
                if !message.starts_with(model::CLOSE_BLOCKED) {
                    self.error(message);
                }
                self.request(Request::List);
            }
            // Keep setup failures in the same manager overlay as the
            // installation instructions, including on reconnected displays.
            Origin::GuestTools => self.notice("Guest tools", tr(message)),
            Origin::Applications(id) => {
                if self.0.seamless.failed(id, message) {
                    self.render_later();
                }
            }
            Origin::Console(id) => {
                // Ignore stale console failures if the guest already powered off or is stopping.
                let active = self.read(|state| {
                    state
                        .current()
                        .is_some_and(|view| view.machine.id == id && state.power_of(view).on())
                });
                if active {
                    self.0
                        .display
                        .failed(id, &format!("{} {message}", tr("Could not open display:")));
                }
            }
            _ if message.starts_with(model::LIBRARY_BUSY) => {
                let owner = &message[model::LIBRARY_BUSY.len()..];
                self.error(&format!("{}{owner}", tr(model::LIBRARY_BUSY)));
            }
            _ if message.starts_with(model::DISK_IN_USE) => self.disk_conflict(message),
            _ => {
                self.update(|state| {
                    if !state.usb_pending.is_empty() {
                        state.usb_pending.clear();
                        state.usb_art_revision = state.usb_art_revision.wrapping_add(1);
                        state.usb = None;
                    }
                });
                self.error(tr(message));
            }
        }
    }

    fn disk_conflict(&self, message: &str) {
        const EXPLANATION: &str = "A process holds a lock on this disk or one of its backing images. It may belong to another workspace or a manager window that was closed. Shut down that VM, or review the disk settings and choose an independent image. No disk has been changed.";
        let owners = message.strip_prefix(model::DISK_IN_USE).unwrap_or("");
        let app = self.clone();
        self.confirm(
            "Disk already in use",
            &format!("{}{owners}", tr(EXPLANATION)),
            "Review disk settings",
            move || {
                if let Some(view) = app.current() {
                    let target = app.clone();
                    app.edit_storage(&view.machine, move |machine| target.save(machine));
                }
            },
        );
    }

    /// Closing the manager only requests a graceful exit.
    pub fn request_close(&self) {
        if self.0.closing.get() || self.0.close_confirm.get().is_some() || self.0.close_requested.get().is_some() {
            return;
        }
        if matches!(
            self.0.session.borrow().pending(),
            Some(Origin::User | Origin::GuestTools | Origin::Shutdown | Origin::ClosingGuests | Origin::PowerOffAll)
        ) {
            self.error("Wait for the current operation to finish before closing.");
            return;
        }
        if self.read(State::any_active) {
            let app = self.clone();
            let serial = self.confirm_modal(
                "Shut down and close?",
                "Ask the VMs started by this window to shut down before closing the manager?",
                "Shut down",
                move || app.request(Request::BeginShutdown(None)),
            );
            self.0.close_confirm.set(serial);
        } else {
            self.finish_close();
        }
    }

    fn finish_close(&self) {
        self.0.close_requested.set(None);
        self.0.session.borrow_mut().clear();
        self.flush_volume();
        self.command(Command::Run(Request::CloseWorkspace { force: false }));
        self.0.closing.set(true);
    }

    fn finish(&self) {
        self.0.display.stop();
        self.0.seamless.close();
        self.0.session.borrow_mut().join();
        self.0.main_loop.main_quit();
    }

    /// Let the display fill the window, or bring the library and tabs back.
    pub fn set_expanded(&self, expanded: bool) {
        if !expanded && self.0.fullscreen.get() {
            return self.toggle_fullscreen();
        }
        self.update(|state| {
            state.tab = Tab::Display;
            state.expanded = expanded;
        });
    }

    pub fn is_fullscreen(&self) -> bool {
        self.0.fullscreen.get()
    }

    /// Expand the display and take the whole screen, or undo both.
    pub fn toggle_fullscreen(&self) {
        let full = !self.0.fullscreen.replace(!self.0.fullscreen.get());
        self.set_expanded(full);
        let Some(native) = self.0.window.native_adapter() else {
            return;
        };
        let app = self.clone();
        self.0.context.spawn_local(async move {
            let set = if full {
                native.fullscreen().await
            } else {
                native.unfullscreen().await
            };
            report(set.map_err(Into::into));
            app.render_later();
        });
    }

    /// Keep the VM display expanded whenever the window enters or leaves fullscreen externally.
    pub fn sync_fullscreen(&self, full: bool) {
        let changed = self.0.fullscreen.replace(full) != full;
        if changed || self.read(|state| state.expanded) != full {
            self.update(|state| {
                if full {
                    state.tab = Tab::Display;
                }
                state.expanded = full;
            });
        } else {
            self.render_later();
        }
    }

    /// Open a modal that records the next key combination as a display shortcut.
    pub fn edit_shortcut(&self, binding: shortcut::Binding) {
        use crate::{
            modal::{Choice, Modal},
            widgets,
        };
        let detail = format!(
            "{}\n\n{}: {}",
            tr("Press the new shortcut or press Escape to cancel."),
            tr("Current shortcut"),
            binding.key().label(),
        );
        let app = self.clone();
        let body = widgets::paragraph(&detail, "ql-dim", 46);
        report(body.and_then(|body| {
            let reset = Choice::plain("Reset", move || {
                app.save_shortcut(binding, binding.default_key())
            });
            let serial = self.show_modal(Modal::new(
                binding.title(),
                body,
                vec![reset, Choice::cancel()],
            ))?;
            self.0.capturing_shortcut.set(Some((serial, binding)));
            Ok(())
        }));
    }

    fn save_shortcut(&self, binding: shortcut::Binding, key: Shortcut) -> bool {
        if binding.conflicts(key) {
            self.error(tr("This shortcut is already in use. Choose another one."));
            return false;
        }
        if let Err(error) = binding.set(key) {
            self.error(&error.to_string());
            return false;
        }
        self.render_later();
        true
    }

    /// Consume a key press only while the shortcut picker is the top dialog.
    pub fn capture_shortcut_key(&self, state: u32, keyval: u32) -> bool {
        let Some((serial, binding)) = self.0.capturing_shortcut.get() else {
            return false;
        };
        if self.top_layer(Layer::serial) != Some(serial) {
            return false;
        }
        if keyval == crate::keys::value::ESCAPE {
            self.close_modal(serial);
            return true;
        }
        if shortcut::is_modifier_key(keyval) {
            return true;
        }
        if let Some(chosen) = Shortcut::new(state, keyval) {
            if self.save_shortcut(binding, chosen) {
                self.close_modal(serial);
            }
        }
        true
    }

    pub fn set_window_icon(&self) {
        let window = self.0.window.clone();
        self.0.context.spawn_local(async move {
            let set = async {
                // A named theme icon would replace these pixels and may exceed
                // the native property limit when the theme adds larger sizes.
                window.set_icon(icons::application()?.pop()).await?;
                UiResult::Ok(())
            };
            report(set.await);
        });
    }
}
