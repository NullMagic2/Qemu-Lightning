//! Module: lightning.manager.display
//! Purpose: Show the selected machine's screen inside the manager window.
//! Created: 2026-12-25
//! Architecture: This file owns the widgets and the current connection. screen.rs draws and takes
//! input, engine.rs runs the connection's thread, and viewer.rs and vnc.rs speak to QEMU.
//! direct.rs describes GPU frames that the window draws without a copy.
mod bell;
pub mod direct;
pub mod dmabuf;
pub mod engine;
pub(crate) mod files;
pub mod picture;
mod screen;
mod footer;
pub mod sound;
pub mod viewer;
pub mod vnc;

use crate::{
    app::App,
    corners, drag,
    i18n::tr,
    icons::{self, Glyph, Ink},
    pages::controls,
    sky::Shape,
    state::Power,
    widgets::{self, report, Panel, UiResult},
};
use engine::{Address, Engine, Input, Key, Outbox};
use hextk::{
    widget_box::WidgetBox,
    widget_layout::{WidgetAlignment, WidgetLayoutAxis},
    widget_object::OwnedWidget,
    Button,
};
use screen::Screen;
use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
};
use uuid::Uuid;

const RADIUS: u32 = 12;
const EXPAND_EDGE: i16 = 9;
const EXPAND_ICON: u32 = 24;
const EXPAND_HIDE_MS: u64 = 3000;
const EXPAND_CORNER_PX: f64 = 8.0;
const LOGO: u32 = 48;
const NOTICE_GAP: i16 = 12;
const NOTICE_CHARACTERS: i32 = 52;

#[derive(Clone)]
pub struct Display(Rc<Inner>);

struct Inner {
    panel: Panel,
    footer: footer::Footer,
    screen: Screen,
    notice: Panel,
    message: WidgetBox,
    expand: Button,
    key: RefCell<String>,
    expanded: Cell<bool>,
    visible: Cell<bool>,
    dialog_covered: Cell<bool>,
    window_focused: Cell<bool>,
    seamless_active: Cell<bool>,
    seamless_rendering: Cell<bool>,
    seamless_floor: Cell<Option<(u32, u32)>>,
    live_direct: RefCell<Option<(hextk::DmabufFrame, (u32, u32))>>,
    expand_epoch: Cell<u64>,
    expand_hovered: Cell<bool>,
    machine: Cell<Option<Uuid>>,
    engine: RefCell<Option<Rc<Engine>>>,
    problem: RefCell<Option<String>>,
    /// The guest has sent a picture since the connection started.
    shown: Cell<bool>,
    source_size: Cell<Option<(u32, u32)>>,
    /// Another window took over the viewer connection cleanly; offer a Reconnect button.
    detached: Cell<bool>,
    sound: Cell<bool>,
    muted: Cell<bool>,
    drags: drag::Registry,
    app: RefCell<Option<App>>,
}

impl Display {
    pub fn new(drags: drag::Registry) -> UiResult<Self> {
        let screen = Screen::new()?;
        let message = widgets::column(NOTICE_GAP);
        widgets::center(&message)?;
        widgets::align(
            &message,
            WidgetLayoutAxis::Horizontal,
            WidgetAlignment::Center,
        )?;
        let notice = widgets::panel(message.clone(), "ql-off")?;
        let expand = widgets::icon_button(
            Glyph::Expand,
            EXPAND_ICON,
            Ink::Accent,
            tr("Full screen"),
            "ql-expand",
        )?;
        widgets::align(&expand, WidgetLayoutAxis::Horizontal, WidgetAlignment::End)?;
        widgets::align(&expand, WidgetLayoutAxis::Vertical, WidgetAlignment::Start)?;
        widgets::margins(&expand, [0, EXPAND_EDGE, EXPAND_EDGE, 0])?;
        let layers = hextk::Overlay::new();
        layers.add(&OwnedWidget::new(screen.area()))?;
        layers.add_overlay(&OwnedWidget::new(notice.clone()))?;
        layers.add_overlay(&OwnedWidget::new(expand.clone()))?;
        let panel = widgets::panel(layers, "ql-screen")?;
        let slot = screen.slot();
        widgets::grow(&slot, panel.clone())?;
        let footer = footer::Footer::new()?;
        widgets::add(&slot, footer.row.clone())?;
        screen.fit_panel(&panel, &footer.row)?;
        Ok(Self(Rc::new(Inner {
            panel,
            footer,
            screen,
            notice,
            message,
            expand,
            key: RefCell::default(),
            expanded: Cell::new(false),
            visible: Cell::new(true),
            dialog_covered: Cell::new(false),
            window_focused: Cell::new(true),
            seamless_active: Cell::new(false),
            seamless_rendering: Cell::new(false),
            seamless_floor: Cell::new(None),
            live_direct: RefCell::default(),
            expand_epoch: Cell::new(0),
            expand_hovered: Cell::new(false),
            machine: Cell::new(None),
            engine: RefCell::default(),
            problem: RefCell::default(),
            shown: Cell::new(false),
            source_size: Cell::new(None),
            detached: Cell::new(false),
            sound: Cell::new(false),
            muted: Cell::new(false),
            drags,
            app: RefCell::default(),
        })))
    }

    /// Connect the widgets once the application exists.
    pub fn attach(&self, app: &App) -> UiResult {
        self.0.footer.attach(app)?;
        *self.0.app.borrow_mut() = Some(app.clone());
        let handle = app.clone();
        self.0.expand.connect_clicked(move |_| {
            handle.toggle_fullscreen();
        })?;
        // In fullscreen only, hovering keeps the restore button visible.
        let button = self.0.expand.widget();
        widgets::listen(
            &button,
            &[widgets::interest::ENTER_NOTIFY, widgets::interest::LEAVE_NOTIFY],
        )?;
        let display = self.clone();
        button.connect_event(move |event| {
            match event.event.get_event_type() {
                hextk::gdk_event::GdkEventType::EnterNotify => {
                    display.0.expand_hovered.set(true);
                    display.0.expand_epoch.set(display.0.expand_epoch.get().wrapping_add(1));
                }
                hextk::gdk_event::GdkEventType::LeaveNotify => {
                    display.0.expand_hovered.set(false);
                    display.reveal_expand();
                }
                _ => {}
            }
            false
        })?;
        // Nudging the very top-right 8 px corner edge reveals the auto-hidden button without
        // blocking a guest window's close button inside the display.
        let display = self.clone();
        self.0.screen.area().widget().connect_event(move |event| {
            if let hextk::gdk_event::GdkEventPayload::Motion { pointer, .. } = event.event.payload() {
                let area = event.widget.allocation();
                if display.0.expanded.get()
                    && area.width > 0
                    && pointer.position.x >= f64::from(area.width) - EXPAND_CORNER_PX
                    && pointer.position.y <= EXPAND_CORNER_PX
                {
                    display.reveal_expand();
                }
            }
            false
        })?;
        self.reveal_expand();
        let display = self.clone();
        self.0
            .screen
            .connect(app, move |input| display.input(input))?;
        files::connect(self, app)
    }

    /// Re-register the drop destination once the toplevel window is realized and its context is ready.
    pub fn refresh_drop_target(&self) -> UiResult {
        files::register_drop_target(self)
    }

    /// The display's widget, taken from the window that is being replaced.
    pub fn detached(&self) -> UiResult<OwnedWidget> {
        let widget = OwnedWidget::new(self.0.screen.slot());

        if widget.widget_state().has_container_parent() {
            widget.remove_from_parent()?;
        }
        self.0.key.take();
        Ok(widget)
    }

    pub fn machine(&self) -> Option<Uuid> {
        self.0.machine.get()
    }

    /// A console was requested for this machine.
    pub fn expect(&self, id: Uuid) {
        self.stop();
        self.0.machine.set(Some(id));
    }

    pub fn stop(&self) {
        self.disconnect();
        self.0.machine.set(None);
        self.0.detached.set(false);
        self.0.problem.take();
        self.0.muted.set(false);
    }

    fn disconnect(&self) {
        // Send key/button ups and disarm the old VM before dropping its engine.
        self.0.screen.release_input();
        self.0.engine.take();
        self.0.live_direct.take();
        if let (Some(id), Some(app)) = (self.machine(), self.0.app.borrow().clone()) {
            app.seamless().clear_gpu_scanout(id);
        }
        self.0.shown.set(false);
        self.0.source_size.set(None);
        self.0.sound.set(false);
        self.0.screen.clear();
        self.fit_frame();
    }

    /// Guest pixels and the corresponding logical panel bounds.
    pub fn geometry(&self) -> Option<((u32, u32), hextk::GdkRectangle)> {
        let source = self.0.source_size.get()?;
        let slot = self.0.screen.slot().widget().allocation();
        Some((source, self.0.screen.frame(slot)))
    }

    // Resolution changes can arrive without a window allocation. Move the
    // panel, its overlays and the drop surface together and erase old edges.
    fn fit_frame(&self) {
        let slot = self.0.screen.slot().widget();
        report(self.0.screen.allocate(slot.allocation(), &self.0.panel.widget(), &self.0.footer.row.widget()));
    }

    pub fn available(&self, slot: hextk::GdkRectangle) -> hextk::GdkRectangle {
        self.0.screen.available(slot)
    }

    pub fn failed(&self, id: Uuid, message: &str) {
        if self.machine() == Some(id) {
            self.disconnect();
            *self.0.problem.borrow_mut() = Some(message.to_owned());
            self.render_later();
        }
    }

    fn render_later(&self) {
        if let Some(app) = self.0.app.borrow().as_ref() {
            app.render_later();
        }
    }

    pub fn connect_viewer(&self, path: &Path) {
        self.connect(Address::Viewer(path.to_owned()));
    }

    pub fn connect_vnc(&self, path: &Path) {
        let app = self.0.app.borrow().clone();
        let compress = app.as_ref().is_some_and(|app| app.read(|state| state.remote));
        // Do not play the same local stream through both QEMU and VNC.
        let latency_ms = app.and_then(|a| a.current()).and_then(|view| {
            let machine = view.machine;
            (machine.audio.output && (compress || machine.console_audio(false)))
                .then_some(machine.audio.latency_ms)
        });
        self.connect(Address::Vnc {
            path: path.to_owned(),
            compress,
            latency_ms,
        });
    }

    fn connect(&self, address: Address) {
        // The selection may have changed while the backend answered.
        let (Some(id), Some(app)) = (self.machine(), self.0.app.borrow().clone()) else {
            return;
        };
        self.0.detached.set(false);
        self.disconnect();
        self.0.problem.take();
        let caps = app.window().dmabuf_capabilities();
        let engine = match Engine::start(
            address,
            self.0.screen.target(),
            caps.zero_copy_supported,
            caps.modifiers_supported,
        ) {
            Ok(engine) => Rc::new(engine),
            Err(error) => return self.failed(id, &error.to_string()),
        };
        report(self.set_covered(app.top_layer(|_| ()).is_some()));
        *self.0.engine.borrow_mut() = Some(engine.clone());
        if self.0.seamless_active.get() {
            if let Some((fw, fh)) = self.0.seamless_floor.get() {
                engine.resize_guest(fw, fh);
            }
        }
        self.0.screen.follow(&engine);
        let bell = engine.bell.clone();
        let current = Rc::downgrade(&engine);
        let display = self.clone();
        app.context().spawn_local(async move {
            loop {
                bell.rung().await;
                let Some(engine) = current.upgrade() else {
                    return;
                };
                display.receive(id, engine.take());
            }
        });
        self.render_later();
    }

    /// What the display hides of `target`, while it is shown.
    pub fn shape_in(&self, target: &hextk::widget::WidgetState) -> Option<Shape> {
        self.0.screen.shape_in(target)
    }

    fn sync_cover_state(&self) -> UiResult {
        // When application sharing is active, never render twice: only draw the main-window
        // Display while the Qemu-Lightning window holds focus, and keep the background engine
        // running only while either the visible focused Display or a focused/initial shared
        // window group actually needs frames.
        let ui_hidden = self.0.dialog_covered.get() || !self.0.visible.get();
        let draw_paused = self.0.seamless_active.get() && !self.0.window_focused.get();
        let seamless_rendering =
            self.0.seamless_active.get() && self.0.seamless_rendering.get();
        let pause_engine = (ui_hidden || draw_paused) && !seamless_rendering;
        self.0.screen.set_draw_paused(draw_paused)?;
        self.0.screen.set_covered(ui_hidden, pause_engine)
    }

    /// Say whether a dialog hides the display.
    pub fn set_covered(&self, covered: bool) -> UiResult {
        self.0.dialog_covered.set(covered);
        self.sync_cover_state()
    }

    pub(crate) fn set_window_focused(&self, focused: bool) {
        if self.0.window_focused.replace(focused) != focused {
            report(self.sync_cover_state());
        }
    }

    pub(crate) fn set_seamless_rendering(&self, rendering: bool) {
        if self.0.seamless_rendering.replace(rendering) != rendering {
            report(self.sync_cover_state());
        }
    }

    pub(crate) fn set_seamless_active(&self, active: bool) {
        if !active {
            self.0.seamless_rendering.set(false);
            if self.0.seamless_floor.take().is_some() {
                if let Some(engine) = self.0.engine.borrow().as_ref() {
                    engine.resize_guest(0, 0);
                }
            }
        }
        if self.0.seamless_active.replace(active) != active {
            report(self.sync_cover_state());
        }
    }

    pub(crate) fn live_dmabuf(&self, id: Uuid) -> Option<(hextk::DmabufFrame, (u32, u32))> {
        if self.machine() != Some(id) {
            return None;
        }
        self.0.live_direct.borrow().clone()
    }

    /// Expand the guest virtual display so floating and maximized shared windows fit 1:1.
    pub(crate) fn ensure_seamless_display_size(&self, id: Uuid, width: u32, height: u32) {
        if self.machine() != Some(id) || width < 640 || height < 480 {
            return;
        }
        let (width, height) = (width.clamp(640, 3840), height.clamp(480, 2160));
        let next = match self.0.seamless_floor.get() {
            Some((fw, fh)) => (fw.max(width), fh.max(height)),
            None => (width, height),
        };
        let floor_grew = self.0.seamless_floor.replace(Some(next)) != Some(next);
        let current = self.0.source_size.get().unwrap_or((0, 0));
        if !floor_grew && current.0 >= next.0 && current.1 >= next.1 {
            return;
        }
        if let Some(engine) = self.0.engine.borrow().as_ref() {
            engine.resize_guest(next.0, next.1);
        }
    }

    /// Restore the host cursor immediately when leaving the Display tab.
    pub fn set_visible(&self, visible: bool) {
        if self.0.visible.replace(visible) == visible {
            return;
        }
        report(self.sync_cover_state());
        self.0.screen.set_visible(visible);
        if visible {
            self.reveal_expand();
        }
    }

    /// The overlay is fullscreen-only. Leaving fullscreen also invalidates
    /// any pending timeout for the restore button.
    fn reveal_expand(&self) {
        report(widgets::set_shown(&self.0.expand.widget(), self.0.expanded.get()));
        let epoch = self.0.expand_epoch.get().wrapping_add(1);
        self.0.expand_epoch.set(epoch);
        if !self.0.expanded.get() {
            return;
        }
        let Some(app) = self.0.app.borrow().clone() else {
            return;
        };
        let display = self.clone();
        let _ = app.main_loop().timeout_add(EXPAND_HIDE_MS, move || {
            display.hide_idle_restore(epoch);
            false
        });
    }

    fn hide_idle_restore(&self, epoch: u64) {
        if self.0.expanded.get()
            && self.0.expand_epoch.get() == epoch
            && !self.0.expand_hovered.get()
        {
            report(widgets::set_shown(&self.0.expand.widget(), false));
            report(self.0.panel.widget().queue_draw().map_err(Into::into));
        }
    }

    /// Show what the display thread has finished.
    fn receive(&self, id: Uuid, outbox: Outbox) {
        if self.machine() != Some(id) {
            return;
        }
        if outbox.blank || outbox.placed.is_some() {
            self.0.source_size.set(outbox.source_size);
        }
        if outbox.blank {
            self.0.live_direct.take();
            if let Some(app) = self.0.app.borrow().clone() {
                app.seamless().clear_gpu_scanout(id);
            }
            self.0.screen.clear();
        }
        let seamless_direct = outbox
            .direct
            .as_ref()
            .map(|d| (d.frame.clone(), d.size, d.damage));
        if let Some((ref frame, size, _)) = seamless_direct {
            *self.0.live_direct.borrow_mut() = Some((frame.clone(), size));
        }
        let drawn = !outbox.strips.is_empty() || outbox.direct.is_some();

        if drawn && !self.0.shown.replace(true) {
            self.render_later();
        }
        if let Some(placed) = outbox.placed {
            self.0.screen.set_placed(placed);
            self.fit_frame();
        } else if outbox.blank {
            self.fit_frame();
        }
        report(
            self.0
                .screen
                .show(outbox.placed, outbox.strips, outbox.direct),
        );
        if let (Some((frame, size, damage)), Some(app)) =
            (seamless_direct, self.0.app.borrow().clone())
        {
            app.seamless()
                .present_gpu_scanout(id, frame, size, Some(damage));
        }
        if let Some(cursor) = outbox.cursor {
            self.0.screen.set_cursor(cursor);
        }
        if let Some(paths) = outbox.files {
            files::offer(self, paths);
        }
        if outbox.sound && !self.0.sound.replace(true) {
            self.render_later();
        }
        if let Some(reason) = outbox.ended {
            self.release_input();
            // Refresh immediately so a clean guest power-off transitions straight to "Powered off".
            if let Some(app) = self.0.app.borrow().clone() {
                app.request(crate::model::Request::List);
            }
            if reason.is_empty() || reason == "The guest display was closed." {
                // Keep `machine` set until `Request::List` arrives so `synchronize_display`
                // does not fire a racing `Request::Console` against an exiting VM or fight
                // another manager window that just attached to the same running VM.
                self.0.detached.set(true);
                self.disconnect();
                self.render_later();
            } else {
                self.failed(id, &format!("{} {reason}", tr("Could not open display:")));
            }
        }
    }

    fn input(&self, input: Input) {
        if let Input::Armed(held) = input {
            if let Some(state) = self.drag_state() {
                files::set_armed(self, state, held);
                return;
            }
        }
        if let Some(engine) = self.0.engine.borrow().as_ref() {
            engine.input(input);
        }
    }

    pub fn has_sound(&self) -> bool {
        self.0.sound.get()
    }

    pub fn muted(&self) -> bool {
        self.0.muted.get()
    }

    pub fn set_muted(&self, muted: bool) {
        self.0.muted.set(muted);
        self.render_later();

        if let Some(engine) = self.0.engine.borrow().as_ref() {
            engine.set_muted(muted);
        }
    }

    pub fn send_control_alt_delete(&self) {
        /// Evdev codes and key symbols of Ctrl, Alt and Delete.
        const KEYS: [(u32, u32); 3] = [(29, 0xffe3), (56, 0xffe9), (111, 0xffff)];

        for down in [true, false] {
            for (evdev, symbol) in KEYS {
                self.input(Input::Key(Key {
                    evdev,
                    symbol,
                    down,
                }));
            }
        }
        self.0.screen.focus();
    }

    /// Leave fullscreen and ignore guest input until the next console click.
    pub fn release_input(&self) {
        self.0.screen.release_input();
        if let Some(app) = self.0.app.borrow().clone() {
            if app.is_fullscreen() || app.read(|s| s.expanded) {
                app.set_expanded(false);
            }
        }
    }

    pub fn render(&self, app: &App, power: Option<Power>, expanded: bool) -> UiResult {
        let fullscreen = expanded && app.is_fullscreen();
        self.0.screen.set_fullscreen(fullscreen);
        let radius = if !expanded {
            RADIUS
        } else if fullscreen {
            0
        } else {
            corners::radius(app.window())
        };
        self.0.screen.set_radius(radius);
        let live = power.is_some_and(Power::on) && self.0.shown.get();
        let detached = self.0.detached.get();
        let problem = self.0.problem.borrow().clone();
        let (machine, user_owned) = app.read(|state| {
            match state.current() {
                Some(view) => (Some(view.machine.name.clone()), view.user_owned),
                None => (None, true),
            }
        });
        let shortcut = crate::shortcut::current().label();
        self.0.footer.render(app, expanded, &shortcut)?;
        if !expanded {
            widgets::set_shown(&self.0.expand.widget(), false)?;
        }
        let key = format!(
            "{power:?}{expanded}{live}{detached}{problem:?}{machine:?}{user_owned}{shortcut}"
        );

        if self.0.expanded.replace(expanded) != expanded {
            let glyph = if expanded {
                Glyph::Restore
            } else {
                Glyph::Expand
            };
            widgets::set_icon(&self.0.expand, glyph, EXPAND_ICON, Ink::Accent)?;
            self.expand(app, expanded)?;
            self.fit_frame();
            self.reveal_expand();
        }
        if self.0.key.replace(key.clone()) == key {
            return Ok(());
        }
        let paused = power == Some(Power::Paused) && problem.is_none();
        widgets::set_class(&self.0.panel.widget(), "live", live && !paused)?;
        widgets::set_class(&self.0.notice.widget(), "paused", paused && live)?;
        widgets::set_shown(&self.0.notice.widget(), !live || paused)?;
        widgets::clear(&self.0.message)?;

        if !live || paused {
            self.notice(app, power, user_owned, problem.as_deref())?;
        }
        let caption = tr(if expanded {
            "Leave full screen"
        } else {
            "Full screen"
        });
        let tip = format!("{caption} ({shortcut})");
        self.0.expand.widget().set_tooltip_text(Some(&tip))?;
        widgets::name(&self.0.expand, caption)
    }

    /// Text and the one useful button over an empty or paused screen.
    fn notice(
        &self,
        app: &App,
        power: Option<Power>,
        user_owned: bool,
        problem: Option<&str>,
    ) -> UiResult {
        let message = &self.0.message;
        let detached = self.0.detached.get();
        let text = match (power, user_owned, problem) {
            (Some(_), false, _) => "This virtual machine belongs to another user.",
            (_, _, Some(_)) => "Needs attention",
            (None, _, _) => "No machine selected",
            (Some(Power::Running), _, _) if detached => "Display open in another window",
            (Some(Power::Running), _, _) => "Connecting to the display…",
            (Some(power), _, _) => power.title(),
        };
        let title = widgets::label(tr(text), "")?;
        widgets::align(
            &title,
            WidgetLayoutAxis::Horizontal,
            WidgetAlignment::Center,
        )?;
        let logo = app
            .read(|state| state.current().and_then(|view| icons::guest(&view.machine)))
            .filter(|_| user_owned && problem.is_none() && power == Some(Power::Off));

        if let Some(logo) = logo {
            let logo = icons::picture(logo, LOGO, LOGO)?;
            widgets::add(message, logo)?;
        }
        widgets::add(message, title)?;

        if let Some(problem) = problem.filter(|_| user_owned) {
            let detail = widgets::paragraph(problem, "ql-detail", NOTICE_CHARACTERS)?;
            widgets::add(message, detail)?;
        }
        let button = if !user_owned {
            None
        } else {
            match (power, problem) {
                (_, Some(_)) => {
                    let button = widgets::button(None, tr("Reconnect display"), "ql-berry")?;
                    let app = app.clone();
                    button.connect_clicked(move |_| app.reconnect_display())?;
                    Some(button)
                }
                (Some(Power::Running), _) if detached => {
                    let button = widgets::button(None, tr("Reconnect display"), "ql-berry")?;
                    let app = app.clone();
                    button.connect_clicked(move |_| app.reconnect_display())?;
                    Some(button)
                }
                (Some(Power::Off), _) => {
                    let button = widgets::button(None, tr("Start"), "ql-berry")?;
                    let app = app.clone();
                    button.connect_clicked(move |_| app.toggle_power())?;
                    Some(button)
                }
                (Some(Power::Paused), _) => Some(controls::toggle(app, Power::Paused, true)?),
                _ => None,
            }
        };

        if let Some(button) = button {
            widgets::align(
                &button,
                WidgetLayoutAxis::Horizontal,
                WidgetAlignment::Center,
            )?;
            widgets::add(message, button)?;
        }
        OwnedWidget::new(message.clone()).show_all()?;
        Ok(())
    }

    /// An expanded display fills the window and shares its corners.
    fn expand(&self, app: &App, expanded: bool) -> UiResult {
        let radius = if !expanded {
            RADIUS
        } else if app.is_fullscreen() {
            0
        } else {
            corners::radius(app.window())
        };
        self.0.screen.set_radius(radius);

        for widget in [self.0.panel.widget(), self.0.notice.widget()] {
            widgets::set_class(&widget, "expanded", expanded)?;
        }
        Ok(())
    }

    fn drag_state(&self) -> Option<std::sync::Arc<drag::State>> {
        self.drag_state_for(self.machine()?)
    }

    pub(crate) fn drag_state_for(&self, id: Uuid) -> Option<std::sync::Arc<drag::State>> {
        let registry = self.0.drags.lock().ok()?;
        registry.get(&id).and_then(std::sync::Weak::upgrade)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dismissing_a_dialog_does_not_resume_the_hidden_desktop() -> UiResult {
        let display = Display::new(drag::Registry::default())?;
        display.set_visible(false);
        assert!(display.0.screen.covered());
        // Seamless shared windows keep the background engine alive without causing
        // hidden main-window UI redraws while another tab is open.
        display.set_seamless_active(true);
        assert!(display.0.screen.covered());
        display.set_seamless_active(false);
        display.set_covered(true)?;
        display.set_covered(false)?;
        assert!(display.0.screen.covered());
        display.set_visible(true);
        assert!(!display.0.screen.covered());
        Ok(())
    }

    #[test]
    fn focus_gated_sharing_never_renders_both_windows_at_once() -> UiResult {
        let display = Display::new(drag::Registry::default())?;
        // Without sharing active, unfocusing the manager window does not pause Display drawing.
        display.set_window_focused(false);
        assert!(!display.0.screen.draw_paused());
        assert!(!display.0.screen.engine_paused());

        // With sharing active and a shared window focused: Display pauses drawing while engine pumps.
        display.set_seamless_active(true);
        display.set_seamless_rendering(true);
        assert!(display.0.screen.draw_paused());
        assert!(!display.0.screen.covered());
        assert!(!display.0.screen.engine_paused());

        // Neither manager nor shared window focused: both pause and engine idles.
        display.set_seamless_rendering(false);
        assert!(display.0.screen.draw_paused());
        assert!(display.0.screen.engine_paused());

        // Manager window focused on Display tab: Display renders, shared windows stay paused.
        display.set_window_focused(true);
        assert!(!display.0.screen.draw_paused());
        assert!(!display.0.screen.engine_paused());

        // Stopping sharing restores normal Display drawing regardless of focus.
        display.set_window_focused(false);
        display.set_seamless_active(false);
        assert!(!display.0.screen.draw_paused());
        assert!(!display.0.screen.engine_paused());
        Ok(())
    }

    #[test]
    fn overlay_only_appears_in_fullscreen() -> UiResult {
        let display = Display::new(drag::Registry::default())?;
        let button = display.0.expand.widget();
        display.reveal_expand();
        display.hide_idle_restore(display.0.expand_epoch.get());
        assert!(!button.is_visible());

        display.0.expanded.set(true);
        display.reveal_expand();
        let fullscreen = display.0.expand_epoch.get();
        display.0.expand_hovered.set(true);
        display.hide_idle_restore(fullscreen);
        assert!(button.is_visible());
        display.0.expand_hovered.set(false);
        display.hide_idle_restore(fullscreen);
        assert!(!button.is_visible());

        display.0.expanded.set(false);
        display.reveal_expand();
        display.hide_idle_restore(fullscreen);
        assert!(!button.is_visible());
        Ok(())
    }
}
