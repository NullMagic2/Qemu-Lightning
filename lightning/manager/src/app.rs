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
const APPLICATIONS: Duration = Duration::from_millis(100);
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
    progress: Cell<Option<u64>>,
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
            seamless: Seamless::new(&parts.runtime),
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
            progress: Cell::new(None),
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
        self.rebuild()?;
        self.command(Command::Connect(None));

        if let Some(id) = machine {
            self.0.state.borrow_mut().selected = Some(id);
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
        match Origin::of(&request) {
            Origin::Shutdown(_) | Origin::PowerOffAll => {
                let force = !matches!(
                    request,
                    Request::Action {
                        action: Action::Shutdown,
                        ..
                    }
                );
                self.show_progress(force);
            }
            _ => {}
        }
        self.command(Command::Run(request));
    }

    fn command(&self, command: Command) {
        let sent = self.0.session.borrow_mut().send(command);

        if sent.is_err() {
            self.worker_stopped();
        }
    }

    fn worker_stopped(&self) {
        self.clear_progress();
        self.0.closing.set(false);
        self.error("The management worker has stopped.");
    }

    fn show_progress(&self, force: bool) {
        self.clear_progress();
        let (title, detail) = if force {
            (
                "Powering off…",
                tr("Waiting for QEMU and its helper processes to exit.").to_owned(),
            )
        } else {
            const WAITING: &str = "Waiting for the guest to shut down (up to {seconds} seconds). If it does not respond, a power-off choice will appear.";
            let seconds = model::SHUTDOWN_GRACE_SECONDS.to_string();
            ("Shutting down…", tr(WAITING).replace("{seconds}", &seconds))
        };
        self.0.progress.set(self.progress(title, &detail));
    }

    fn clear_progress(&self) {
        if let Some(serial) = self.0.progress.take() {
            self.close_modal(serial);
        }
    }

    pub fn action(&self, action: Action) {
        if let Some(view) = self.current() {
            self.request(Request::Action {
                id: view.machine.id,
                action,
            });
        }
    }

    /// The main control button: start, pause or resume.
    pub fn toggle_power(&self) {
        let Some(view) = self.current() else {
            return;
        };
        self.action(match Power::of(&view) {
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
            state.selected = None;
        });
        self.command(Command::Connect(remote));
    }

    /// Save an edited machine and leave any failure to the common error dialog.
    pub fn save(&self, machine: Machine) {
        self.request(Request::Save(machine));
    }

    /// Keep one display connection, to the selected machine, while it has a running guest.
    fn synchronize_display(&self) {
        let wanted = self
            .current()
            .filter(|view| Power::of(view).on())
            .map(|view| view.machine.id);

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
        self.0.display.stop();
        self.render_later();
    }

    fn tick(&self) -> bool {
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

    /// Repeated questions wait until nothing the user asked for is pending.
    fn poll_backend(&self) {
        let ready = {
            let session = self.0.session.borrow();
            session.connected && session.idle()
        };

        if !ready || self.0.closing.get() {
            return;
        }
        if self.0.refreshed.get().elapsed() >= REFRESH {
            self.0.refreshed.set(Instant::now());
            self.request(Request::List);
        } else if self.0.applications.get().elapsed() >= APPLICATIONS {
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
            Reply::Applications { id, data } => {
                if self.0.seamless.update(id, data) {
                    self.render_later();
                }
            }
            Reply::UsbDevices {
                machine,
                devices,
                running,
            } => self.update(|state| {
                if state.selected == Some(machine.id) {
                    state.usb = Some(UsbList {
                        machine,
                        devices,
                        running,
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
                        && old.state == new.state
                        && old.details == new.details
                        && old.owned == new.owned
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
        if matches!(origin, Origin::Shutdown(_) | Origin::PowerOffAll) {
            self.clear_progress();
        }
        // Lists on the open page may have changed with this operation.
        self.update(|state| {
            state.snapshots = None;
            state.usb = None;
        });
        self.request(Request::List);
    }

    fn failed(&self, origin: Origin, message: &str) {
        let app = self.clone();

        match origin {
            Origin::Close => {
                self.clear_progress();
                self.0.closing.set(false);

                if message.starts_with(model::CLOSE_BLOCKED) {
                    self.confirm("Power off VMs?", "Some guests did not respond to normal shutdown. Powering them off immediately can lose unsaved guest data. Cancel keeps the manager open.", "Power off", move || app.close(true));
                    self.request(Request::List);
                } else {
                    self.error(message);
                }
            }
            Origin::Shutdown(id) => {
                self.clear_progress();

                if message.starts_with(model::SHUTDOWN_BLOCKED) {
                    self.confirm("Guest did not shut down", "The guest did not respond to normal shutdown. Recovery environments may ignore the power button. Power-off stops this VM immediately and can lose unsaved guest data.", "Power off", move || app.request(Request::Action { id, action: Action::PowerOff }));
                    self.request(Request::List);
                } else {
                    self.error(message);
                }
            }
            Origin::Applications(id) => {
                if self.0.seamless.failed(id, message) {
                    self.render_later();
                }
            }
            Origin::Console(id) => {
                // Ignore stale console failures if the guest already powered off or is stopping.
                let active = self
                    .current()
                    .is_some_and(|view| view.machine.id == id && Power::of(&view).on());
                if active {
                    self.0
                        .display
                        .failed(id, &format!("{} {message}", tr("Could not open display:")));
                }
            }
            _ if message.starts_with(model::LIBRARY_BUSY) => {
                self.clear_progress();
                let owner = &message[model::LIBRARY_BUSY.len()..];
                self.error(&format!("{}{owner}", tr(model::LIBRARY_BUSY)));
            }
            _ if message.starts_with(model::DISK_IN_USE) => self.disk_conflict(message),
            _ => {
                self.clear_progress();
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

    /// Ordinary close always requests a graceful exit. Only the separate
    /// confirmation after a timeout may send a forced close.
    pub fn request_close(&self) {
        if self.0.closing.get() || self.0.close_confirm.get().is_some() {
            return;
        }
        if matches!(
            self.0.session.borrow().pending(),
            Some(Origin::User | Origin::Shutdown(_) | Origin::PowerOffAll)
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
                move || app.close(false),
            );
            self.0.close_confirm.set(serial);
        } else {
            self.close(false);
        }
    }

    fn close(&self, force: bool) {
        self.0.session.borrow_mut().clear();
        if force || self.read(State::any_active) {
            self.show_progress(force);
        }
        self.flush_volume();
        self.command(Command::Run(Request::CloseWorkspace { force }));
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
