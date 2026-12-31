//! Module: lightning.manager.display.screen
//! Purpose: Draw the guest's strips and turn window events into guest input.
//! Created: 2026-12-25
//! Architecture: A native display surface draws into the manager's own window, so corners and layers
//! above it blend. Drawing places finished strips, or lets the GPU read the guest's own buffer.
use super::{
    engine::{Button, Cursor, Direct, Engine, Input, Key, COORDINATES},
    picture::{self, Area, Strip, Target},
    RADIUS,
};
use crate::{
    app::App,
    keys,
    sky::Shape,
    tiles::{self, Scale, Tile},
    widgets::{self, interest, report, UiResult},
};
use hextk::{
    gdk_desktop::{GdkCursor, GdkCursorSurface},
    gdk_event::{GdkEventMask, GdkEventPayload, GdkEventPoint, GdkEventType, GdkScrollDirection},
    geometry::PixelRect,
    surface::RgbaPixel,
    widget::{WidgetDrawContext, WidgetState},
    widget_box::WidgetBox,
    DmabufFrame, DmabufSurface, GdkRectangle,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

const SCROLL_PAUSE: Duration = Duration::from_millis(160);

/// Mouse button numbers as the desktop reports them.
const PRIMARY: u32 = 1;
const BUTTONS: [(u32, Button); 5] = [
    (PRIMARY, Button::Left),
    (2, Button::Middle),
    (3, Button::Right),
    (8, Button::Side),
    (9, Button::Extra),
];

type Send = Rc<dyn Fn(Input)>;

#[derive(Clone)]
pub struct Screen(Rc<Inner>);

struct Inner {
    // The unconstrained space supplies resize hints. The actual native
    // console and its input region occupy only the fitted guest picture.
    slot: WidgetBox,
    area: DmabufSurface,
    strips: RefCell<BTreeMap<u32, Tile>>,
    /// The guest's own buffer, shown instead of strips.
    live: RefCell<Option<DmabufFrame>>,
    /// Buffer IDs that the window's GPU already validated (covers double/triple-buffered swapchains).
    imported: RefCell<Vec<u64>>,
    placed: Cell<Area>,
    target: Cell<Target>,
    radius: Cell<u32>,
    fullscreen: Cell<bool>,
    engine: RefCell<Weak<Engine>>,
    unseen: Cell<bool>,
    /// A dialog or another tab hides the display widget.
    covered: Cell<bool>,
    /// A shared guest window holds focus, so suppress main-window redraws while keeping input live.
    draw_paused: Cell<bool>,
    /// Whether the background display thread itself is paused.
    engine_covered: Cell<bool>,
    /// Whether the Display tab is currently visible in the shell.
    visible: Cell<bool>,
    // Preserve keysyms for key-up on VNC servers without scan codes.
    held: RefCell<BTreeMap<u32, u32>>,
    buttons: Cell<u32>,
    released: Cell<bool>,
    wheel: Cell<(f64, f64)>,
    wheel_at: Cell<Option<Instant>>,
    pointer: Cell<Option<GdkEventPoint>>,
    hovered: Cell<bool>,
    cursor: RefCell<Option<Option<Cursor>>>,
    cursor_epoch: Cell<u64>,
    app: RefCell<Option<App>>,
    send: RefCell<Option<Send>>,
}

impl Screen {
    pub fn new() -> UiResult<Self> {
        let screen = Self(Rc::new(Inner {
            slot: widgets::column(0),
            area: DmabufSurface::new(),
            strips: RefCell::default(),
            live: RefCell::default(),
            imported: RefCell::default(),
            placed: Cell::default(),
            target: Cell::default(),
            radius: Cell::new(RADIUS),
            fullscreen: Cell::new(false),
            engine: RefCell::default(),
            unseen: Cell::new(false),
            covered: Cell::new(false),
            draw_paused: Cell::new(false),
            engine_covered: Cell::new(false),
            visible: Cell::new(false),
            held: RefCell::default(),
            buttons: Cell::new(0),
            released: Cell::new(true),
            wheel: Cell::default(),
            wheel_at: Cell::new(None),
            pointer: Cell::new(None),
            hovered: Cell::new(false),
            cursor: RefCell::default(),
            cursor_epoch: Cell::new(0),
            app: RefCell::default(),
            send: RefCell::default(),
        }));
        let widget = screen.0.area.widget();
        widget.set_can_focus(true)?;
        widgets::listen(
            &widget,
            &[
                GdkEventMask::POINTER_MOTION,
                GdkEventMask::BUTTON_PRESS,
                GdkEventMask::BUTTON_RELEASE,
                interest::KEY_PRESS,
                interest::KEY_RELEASE,
                interest::ENTER_NOTIFY,
                interest::LEAVE_NOTIFY,
                interest::FOCUS_CHANGE,
                GdkEventMask::SCROLL,
                GdkEventMask::SMOOTH_SCROLL,
            ],
        )?;
        let weak = Rc::downgrade(&screen.0);
        widget.connect_draw(move |draw| {
            if let Some(inner) = weak.upgrade() {
                report(inner.draw(&draw.context));
            }
            true
        })?;
        Ok(screen)
    }

    pub fn slot(&self) -> WidgetBox {
        self.0.slot.clone()
    }

    pub fn fit_panel(&self, panel: &widgets::Panel, footer: &WidgetBox) -> UiResult {
        let frame = panel.widget();
        let row = footer.widget();
        let weak = Rc::downgrade(&self.0);
        self.0.slot.widget().connect_size_allocate(move |area| {
            if let Some(inner) = weak.upgrade() {
                report(Screen(inner).allocate(*area, &frame, &row));
            }
        })?;
        Ok(())
    }

    pub fn available(&self, mut slot: GdkRectangle) -> GdkRectangle {
        if !self.0.fullscreen.get() {
            slot.height = (slot.height - super::footer::HEIGHT - super::footer::GAP).max(0);
        }
        slot
    }

    pub fn frame(&self, slot: GdkRectangle) -> GdkRectangle {
        let available = self.available(slot);
        let placed = self.0.placed.get();
        if self.0.fills_target(placed) {
            return available;
        }
        let mut frame = frame_bounds(available, placed, self.scale());
        // Pin the live image to the toolbar. Center only in fullscreen.
        if !self.0.fullscreen.get() {
            frame.y = slot.y;
        }
        frame
    }

    pub fn allocate(&self, slot: GdkRectangle, panel: &WidgetState, row: &WidgetState) -> UiResult {
        let frame = self.frame(slot);
        if frame.width <= 0 || frame.height <= 0 {
            return Ok(());
        }
        let mut changed = false;
        if panel.allocation() != frame {
            panel.size_allocate(frame)?;
            changed = true;
        }
        if !self.0.fullscreen.get() {
            let width = frame.width.max(150).min(slot.width);
            let footer = GdkRectangle {
                x: (frame.x + frame.width - width).max(slot.x),
                y: frame.y + frame.height + super::footer::GAP,
                width,
                height: super::footer::HEIGHT,
            };
            if row.allocation() != footer {
                row.size_allocate(footer)?;
                changed = true;
            }
        }
        if changed {
            self.0.slot.widget().queue_draw()?;
        }
        Ok(())
    }

    pub fn area(&self) -> DmabufSurface {
        self.0.area.clone()
    }

    pub fn connect(&self, app: &App, send: impl Fn(Input) + 'static) -> UiResult {
        *self.0.app.borrow_mut() = Some(app.clone());
        *self.0.send.borrow_mut() = Some(Rc::new(send));
        let widget = self.0.area.widget();
        let screen = self.clone();
        widget.connect_event(move |event| {
            screen.event(event.event.payload(), event.event.get_event_type())
        })?;
        let screen = self.clone();
        let app = app.clone();
        let last = Cell::new((0, 0));
        self.0.slot.widget().connect_size_allocate(move |area| {
            let empty_target = {
                let current = screen.0.target.get();
                current.width == 0 || current.height == 0
            };
            if last.replace((area.width, area.height)) != (area.width, area.height)
                || (empty_target && area.width > 0 && area.height > 0)
            {
                let screen = screen.clone();
                app.context().post(move || screen.resized());
            }
        })?;
        Ok(())
    }

    fn scale(&self) -> Scale {
        tiles::scale(&self.0.area.widget())
    }

    /// Always measure the available space, never feed a fitted size back to QEMU.
    fn measure(&self) -> Target {
        let widget = self.0.slot.widget();
        let area = self.available(widget.allocation());
        let (above, below) = self.scale();
        let physical = |value: i32| value.max(0) as u32 * above / below;
        // The window rounds edges, not sizes. Matching it keeps a guest of this size sharp.
        let snapped = PixelRect::new(
            area.x.into(),
            area.y.into(),
            area.width.max(0) as u32,
            area.height.max(0) as u32,
        )
        .ok()
        .and_then(|area| widget.get_scale_factor().ok()?.snap_rect(area).ok());
        let (width, height) = snapped.map_or_else(
            || (physical(area.width), physical(area.height)),
            |area| (area.width(), area.height()),
        );
        Target {
            width,
            height,
            radius: self.0.radius.get() * above / below,
            step: above,
            fill_text: self.0.fullscreen.get(),
        }
    }

    pub fn target(&self) -> Target {
        let target = self.measure();
        self.0.target.set(target);
        target
    }

    fn resized(&self) {
        let target = self.measure();

        if self.0.target.replace(target) != target {
            if let Some(engine) = self.0.engine.borrow().upgrade() {
                engine.set_target(target);
            }
        }
    }

    pub fn set_fullscreen(&self, fullscreen: bool) {
        if self.0.fullscreen.replace(fullscreen) != fullscreen {
            self.resized();
            if let Some(app) = self.0.app.borrow().clone() {
                let screen = self.clone();
                app.context().post(move || screen.resized());
            }
        }
    }

    pub fn set_radius(&self, radius: u32) {
        if self.0.radius.replace(radius) != radius {
            self.resized();
        }
    }

    /// The display's panel is opaque under all of this area, in `target`'s coordinates.
    pub fn shape_in(&self, target: &hextk::widget::WidgetState) -> Option<Shape> {
        let widget = self.0.area.widget();
        if !widget.get_mapped() {
            return None;
        }
        let area = widget.allocation();
        let (width, height) = (area.width.max(0) as u32, area.height.max(0) as u32);
        let (x, y) = widget
            .translate_coordinates(target, 0, 0)
            .ok()
            .flatten()
            .unwrap_or((area.x, area.y));
        let area = PixelRect::new(x.into(), y.into(), width, height).ok()?;
        Some(Shape {
            area,
            radius: self.0.radius.get(),
        })
    }

    #[cfg(test)]
    pub(super) fn covered(&self) -> bool {
        self.0.covered.get()
    }

    #[cfg(test)]
    pub(super) fn draw_paused(&self) -> bool {
        self.0.draw_paused.get()
    }

    #[cfg(test)]
    pub(super) fn engine_paused(&self) -> bool {
        self.0.engine_covered.get()
    }

    /// Suppress main-window redraws while a shared guest window holds focus, and
    /// immediately paint the latest frame when the main window regains focus.
    pub fn set_draw_paused(&self, paused: bool) -> UiResult {
        if self.0.draw_paused.replace(paused) != paused && !paused && !self.0.covered.get() {
            self.0.area.widget().queue_draw()?;
        }
        Ok(())
    }

    /// Pause display updates while a dialog hides the display so the guest runs at full speed
    /// without waking the window, and redraw its latest picture when the dialog closes.
    pub fn set_covered(&self, covered: bool, pause_engine: bool) -> UiResult {
        if self.0.engine_covered.replace(pause_engine) != pause_engine {
            if let Some(engine) = self.0.engine.borrow().upgrade() {
                engine.set_covered(pause_engine);
            }
        }
        if self.0.covered.replace(covered) != covered {
            if covered {
                self.disarm();
            } else {
                self.0.area.widget().queue_draw()?;
            }
            self.install_cursor()?;
        }
        Ok(())
    }

    pub fn set_visible(&self, visible: bool) {
        if self.0.visible.replace(visible) == visible {
            return;
        }
        if !visible {
            self.disarm();
        }
        if visible {
            self.resized();
            if let Some(app) = self.0.app.borrow().clone() {
                let screen = self.clone();
                app.context().post(move || screen.resized());
            }
        }
    }

    /// Redraw one part of the display, or all of it.
    fn redraw(&self, part: Option<Area>) -> UiResult {
        let widget = self.0.area.widget();

        if self.0.covered.get() || self.0.draw_paused.get() {
            return Ok(());
        }
        match part.map(|part| self.0.logical(part)) {
            Some(part) if part.width > 0 && part.height > 0 => {
                widget.queue_draw_area(part.x, part.y, part.width, part.height)?;
            }
            Some(_) => {}
            None => widget.queue_draw()?,
        }
        Ok(())
    }

    pub fn follow(&self, engine: &Rc<Engine>) {
        let next = Rc::downgrade(engine);
        if Weak::ptr_eq(&self.0.engine.borrow(), &next) {
            return;
        }
        self.disarm();
        *self.0.engine.borrow_mut() = next;
        if self.0.engine_covered.get() {
            engine.set_covered(true);
        }
        self.resized();
    }

    pub fn clear(&self) {
        self.0.strips.borrow_mut().clear();
        self.0.live.take();
        self.0.imported.borrow_mut().clear();
        self.disarm();
        self.0.placed.set(Area::default());
        self.0.hovered.set(false);
        self.0.cursor.borrow_mut().take();
        report(self.install_cursor());
        let _ = self.0.area.widget().queue_draw();
    }

    pub fn set_placed(&self, placed: Area) {
        self.0.placed.set(placed);
    }

    /// Show what the display thread has finished.
    pub fn show(
        &self,
        placed: Option<Area>,
        strips: BTreeMap<u32, Strip>,
        direct: Option<Direct>,
    ) -> UiResult {
        match direct {
            Some(direct) => self.show_direct(placed, direct),
            None => self.show_strips(placed, strips),
        }
    }

    /// Let the window draw the guest's buffer, unless its GPU cannot read it.
    fn show_direct(&self, placed: Option<Area>, direct: Direct) -> UiResult {
        if let Some(placed) = placed {
            self.0.placed.set(placed);
        }
        if !self.accepts(&direct.frame) {
            if let Some(engine) = self.0.engine.borrow().upgrade() {
                engine.refuse_direct();
            }
            return Ok(());
        }
        self.0.area.set_linear_filter(direct.linear_filter);
        let before = self.0.live.replace(Some(direct.frame));
        self.0.strips.borrow_mut().clear();

        if before.is_none() || placed.is_some() {
            return self.redraw(None);
        }
        let damage = picture::touched(direct.damage, direct.size, self.0.placed.get());
        self.redraw(Some(damage))
    }

    /// Validate each new swapchain buffer once, and notice when drawing the previous frame failed.
    fn accepts(&self, frame: &DmabufFrame) -> bool {
        const REMEMBERED: usize = 8;
        let failed = |frame: &DmabufFrame| frame.last_import_error().is_some();

        if self.0.live.borrow().as_ref().is_some_and(failed) {
            return false;
        }
        let id = frame.buffer_id();
        if self.0.imported.borrow().contains(&id) {
            return true;
        }
        let app = self.0.app.borrow().clone();
        let accepted = app.is_some_and(|app| app.window().try_import_dmabuf(frame).is_ok());
        if accepted {
            let mut imported = self.0.imported.borrow_mut();
            if imported.len() >= REMEMBERED {
                imported.remove(0);
            }
            imported.push(id);
        }
        accepted
    }

    /// Replace the strips that changed and redraw only their part of the window.
    fn show_strips(&self, placed: Option<Area>, strips: BTreeMap<u32, Strip>) -> UiResult {
        if strips.is_empty() {
            return Ok(());
        }
        let mut full = self.0.live.take().is_some();
        let mut tiles = self.0.strips.borrow_mut();

        if let Some(placed) = placed {
            tiles.clear();
            self.0.placed.set(placed);
            full = true;
        }
        let mut damage = Area::default();

        for (top, strip) in strips {
            damage = damage.union(strip.area);
            let place = self.0.logical(strip.area);
            tiles.insert(top, Tile::new(strip, place)?);
        }
        self.0.unseen.set(true);
        self.redraw((!full).then_some(damage))
    }

    pub fn focus(&self) {
        let _ = self.0.area.widget().grab_focus();
    }

    /// Show the guest's pointer shape, or hide the pointer only when the guest asked to hide it
    /// and the pointer is actually over the display surface.
    pub fn set_cursor(&self, cursor: Option<Cursor>) {
        if self.0.cursor.replace(Some(cursor.clone())) == Some(cursor) {
            return;
        }
        if self.0.hovered.get() && !self.0.covered.get() {
            report(self.install_cursor());
        }
    }

    fn install_cursor(&self) -> UiResult {
        let widget = self.0.area.widget();
        let (Some(window), Some(app)) = (widget.get_window(), self.0.app.borrow().clone()) else {
            return Ok(());
        };
        let active = !self.0.released.get()
            && self.0.hovered.get()
            && !self.0.covered.get()
            && widget.get_mapped()
            && self.0.engine.borrow().upgrade().is_some();
        let cursor = if active {
            match self.0.cursor.borrow().clone() {
                Some(Some(shape)) => Some(self.native_cursor(&shape)?),
                Some(None) => Some(self.native_cursor(&Cursor {
                    width: 1,
                    height: 1,
                    hot: (0, 0),
                    pixels: vec![[0; 4]],
                })?),
                None => None,
            }
        } else {
            None
        };
        let epoch = self.0.cursor_epoch.get().wrapping_add(1);
        self.0.cursor_epoch.set(epoch);
        let weak = Rc::downgrade(&self.0);
        app.context().spawn_local(async move {
            if weak
                .upgrade()
                .is_some_and(|inner| inner.cursor_epoch.get() == epoch)
            {
                report(window.set_cursor(cursor.as_ref()).await.map_err(Into::into));
            }
        });
        Ok(())
    }

    fn native_cursor(&self, cursor: &Cursor) -> UiResult<GdkCursor> {
        let pixels: Vec<_> = cursor
            .pixels
            .iter()
            .map(|&[red, green, blue, alpha]| RgbaPixel::new(red, green, blue, alpha))
            .collect();
        let hot = [f64::from(cursor.hot.0), f64::from(cursor.hot.1)];
        // Guest pixels are physical pixels here, and so are the pointer's.
        let (above, below) = self.scale();
        let scale = f64::from(above) / f64::from(below);
        let surface = GdkCursorSurface::new(cursor.width, cursor.height, &pixels, hot, [scale; 2])?;
        let display = self.0.area.widget().get_display()?;
        Ok(GdkCursor::new_from_surface(&display, surface)?)
    }

    fn send(&self, input: Input) {
        let send = self.0.send.borrow().clone();

        if let Some(send) = send {
            send(input);
        }
    }

    /// Restore the host cursor and end every outstanding guest gesture. Drain
    /// the state first because focus changes can synchronously re-enter us.
    pub fn release_held(&self) {
        let held = self.0.held.take();
        let buttons = self.0.buttons.replace(0);
        self.0.pointer.set(None);
        self.0.wheel.set((0.0, 0.0));
        if self.0.hovered.replace(false) {
            report(self.install_cursor());
        }
        if buttons & (1 << PRIMARY) != 0 {
            self.send(Input::Armed(false));
        }
        for (number, button) in BUTTONS {
            if buttons & (1 << number) != 0 {
                self.send(Input::Button {
                    button,
                    down: false,
                });
            }
        }
        for (evdev, symbol) in held {
            self.send(Input::Key(Key {
                evdev,
                symbol,
                down: false,
            }));
        }
    }

    fn disarm(&self) {
        self.0.released.set(true);
        self.release_held();
    }

    pub fn release_input(&self) {
        self.disarm();
        if self.0.area.widget().is_focus() {
            if let Some(app) = self.0.app.borrow().clone() {
                report(app.window().set_focus(None).map_err(Into::into));
            }
        }
    }

    /// Position inside the guest picture. Outside it, the nearest edge.
    pub fn guest_position(&self, point: GdkEventPoint) -> Option<(u32, u32)> {
        let placed = self.0.fitted_place();

        if placed.width <= 1 || placed.height <= 1 {
            return None;
        }
        let along = |position: f64, start: i32, length: i32| {
            let last = f64::from(length - 1);
            let inside = (position - f64::from(start)).clamp(0.0, last);
            (inside / last * f64::from(COORDINATES)).round() as u32
        };
        Some((
            along(point.x, placed.x, placed.width),
            along(point.y, placed.y, placed.height),
        ))
    }

    /// The last pointer position while the primary button is held.
    pub fn dragging(&self) -> Option<GdkEventPoint> {
        self.0
            .pointer
            .get()
            .filter(|_| self.0.buttons.get() & (1 << PRIMARY) != 0)
    }

    /// End the guest's own press before the host takes over a file drag.
    pub fn release_primary(&self) {
        let mask = 1 << PRIMARY;
        if self.0.buttons.replace(self.0.buttons.get() & !mask) & mask != 0 {
            self.send(Input::Armed(false));
            self.send(Input::Button {
                button: Button::Left,
                down: false,
            });
        }
    }

    /// Move the guest pointer while a host file drag hovers over the display.
    pub fn hover(&self, position: GdkEventPoint) {
        // File drag coordinates are needed even before the first click.
        // Do not focus the console or arm keyboard input for a drop.
        if !self.0.covered.get() {
            if let Some((x, y)) = self.guest_position(position) {
                self.send(Input::Pointer { x, y });
            }
        }
    }

    fn point(&self, position: GdkEventPoint) {
        if self.0.released.get() || self.0.covered.get() {
            return;
        }
        self.0.pointer.set(Some(position));

        if let Some((x, y)) = self.guest_position(position) {
            self.send(Input::Pointer { x, y });
        }
    }

    fn event(&self, payload: &GdkEventPayload, kind: GdkEventType) -> bool {
        // A motion, enter event or delayed button-up must not recapture the
        // pointer. Only a fresh click inside the console resumes input.
        if self.0.covered.get() || (self.0.released.get() && kind != GdkEventType::ButtonPress) {
            return false;
        }
        match payload {
            GdkEventPayload::Motion { pointer, .. } => {
                if !self.0.hovered.replace(true) {
                    report(self.install_cursor());
                }
                self.point(pointer.position);
            }
            GdkEventPayload::Button { pointer, button } => {
                // The toolkit also reports a multi-click event after the
                // physical press. Only a real release ends a held drag.
                if !matches!(kind, GdkEventType::ButtonPress | GdkEventType::ButtonRelease) {
                    return true;
                }
                let down = kind == GdkEventType::ButtonPress;
                let Some((_, name)) = BUTTONS.iter().find(|(number, _)| number == button) else {
                    return false;
                };

                let mask = 1 << *button;
                if down {
                    if let Some(app) = self.0.app.borrow().clone() {
                        app.seamless().clear_host_focus();
                        app.display().set_window_focused(true);
                    }
                    self.0.released.set(false);
                    self.focus();
                    if !self.0.hovered.replace(true) {
                        report(self.install_cursor());
                    }
                    self.0.buttons.set(self.0.buttons.get() | mask);
                } else if self.0.buttons.get() & mask == 0 {
                    return true;
                } else {
                    self.0.buttons.set(self.0.buttons.get() & !mask);
                }
                // A click may follow a resize without any pointer motion.
                self.point(pointer.position);

                if *button == PRIMARY {
                    self.send(Input::Armed(down));
                }
                self.send(Input::Button {
                    button: *name,
                    down,
                });
            }
            GdkEventPayload::Scroll {
                direction, delta, ..
            } => self.scroll(*direction, *delta),
            GdkEventPayload::Key {
                state,
                keyval,
                hardware_keycode,
                ..
            } => {
                let down = kind == GdkEventType::KeyPress;
                return self.key(*state, *keyval, *hardware_keycode, down);
            }
            GdkEventPayload::Focus { in_: false } | GdkEventPayload::GrabBroken { .. } => {
                self.disarm();
                return false;
            }
            GdkEventPayload::Crossing { .. } if kind == GdkEventType::EnterNotify => {
                self.0.hovered.set(true);
                report(self.install_cursor());
                return false;
            }
            GdkEventPayload::Crossing { pointer, .. } if kind == GdkEventType::LeaveNotify => {
                // A fast crossing can skip the final in-bounds motion. Let
                // Windows see the desktop edge before the physical release.
                if self.dragging().is_some() {
                    self.point(pointer.position);
                }
                self.0.hovered.set(false);
                report(self.install_cursor());
                return false;
            }
            _ => return false,
        }
        true
    }

    /// Whole wheel steps; smooth scrolling is added up until it makes one.
    fn scroll(&self, direction: GdkScrollDirection, delta: GdkEventPoint) {
        let (x, y) = match direction {
            GdkScrollDirection::Up => (0.0, -1.0),
            GdkScrollDirection::Down => (0.0, 1.0),
            GdkScrollDirection::Left => (-1.0, 0.0),
            GdkScrollDirection::Right => (1.0, 0.0),
            GdkScrollDirection::Smooth => (delta.x, delta.y),
        };
        let now = Instant::now();
        let expired = self
            .0
            .wheel_at
            .replace(Some(now))
            .is_some_and(|last| now.duration_since(last) > SCROLL_PAUSE);
        let (mut across, mut along) = if expired { (0.0, 0.0) } else { self.0.wheel.get() };
        if across * x < 0.0 {
            across = 0.0;
        }
        if along * y < 0.0 {
            along = 0.0;
        }
        across += x;
        along += y;

        for (total, horizontal) in [(&mut across, true), (&mut along, false)] {
            let steps = total.trunc();

            if steps != 0.0 {
                *total -= steps;
                self.send(Input::Wheel {
                    horizontal,
                    steps: steps as i32,
                });
            }
        }
        self.0.wheel.set((across, along));
    }

    fn key(&self, state: u32, symbol: u32, hardware: u16, down: bool) -> bool {
        if down && crate::shortcut::release().matches(state, symbol) {
            self.release_to_host();
            return true;
        }
        if down && crate::shortcut::current().matches(state, symbol) {
            if let Some(app) = self.0.app.borrow().clone() {
                self.release_held();
                app.toggle_fullscreen();
                return true;
            }
        }
        let Some(evdev) = keys::evdev(hardware) else {
            return false;
        };
        let symbol = if down {
            self.0.held.borrow_mut().insert(evdev, symbol);
            symbol
        } else {
            let Some(original) = self.0.held.borrow_mut().remove(&evdev) else {
                return true;
            };
            original
        };
        self.send(Input::Key(Key {
            evdev,
            symbol,
            down,
        }));
        true
    }

    fn release_to_host(&self) {
        if let Some(app) = self.0.app.borrow().clone() {
            app.display().release_input();
        } else {
            self.release_input();
        }
    }
}

/// The display thread fits and snaps the frame once, in physical pixels.
/// Keep the rest of the slot transparent and outside the console hit area.
fn frame_bounds(slot: GdkRectangle, placed: Area, scale: Scale) -> GdkRectangle {
    if placed.is_empty() || slot.width <= 0 || slot.height <= 0 {
        return slot;
    }
    let fit = tiles::logical(placed, scale);
    if (fit.width > slot.width + 1 || fit.height > slot.height + 1) && fit.width > 0 && fit.height > 0 {
        let ratio = (f64::from(slot.width) / f64::from(fit.width))
            .min(f64::from(slot.height) / f64::from(fit.height));
        let width = ((f64::from(fit.width) * ratio).round() as i32).clamp(1, slot.width);
        let height = ((f64::from(fit.height) * ratio).round() as i32).clamp(1, slot.height);
        return GdkRectangle {
            x: slot.x + (slot.width - width) / 2,
            y: slot.y + (slot.height - height) / 2,
            width,
            height,
        };
    }
    let width = fit.width.min(slot.width);
    let height = fit.height.min(slot.height);
    GdkRectangle {
        x: slot.x + fit.x.min(slot.width - width),
        y: slot.y + fit.y.min(slot.height - height),
        width,
        height,
    }
}

impl Inner {
    fn fills_target(&self, placed: Area) -> bool {
        let target = self.target.get();
        self.fullscreen.get()
            && !placed.is_empty()
            && placed.x == 0
            && placed.y == 0
            && placed.width == target.width
            && placed.height == target.height
    }

    /// Damage, tiles and pointer coordinates are local to the fitted widget.
    fn logical(&self, area: Area) -> GdkRectangle {
        let placed = self.placed.get();
        if self.fills_target(placed) && area == placed {
            let alloc = self.area.widget().allocation();
            if alloc.width > 0 && alloc.height > 0 {
                return GdkRectangle {
                    x: 0,
                    y: 0,
                    width: alloc.width,
                    height: alloc.height,
                };
            }
        }
        tiles::logical(
            Area {
                x: area.x.saturating_sub(placed.x),
                y: area.y.saturating_sub(placed.y),
                ..area
            },
            tiles::scale(&self.area.widget()),
        )
    }

    fn draw(&self, context: &WidgetDrawContext) -> UiResult {
        // The surface has no window of its own to draw in, only its parent's.
        let origin = self.area.widget().allocation();
        let live = self.live.borrow().clone();

        match live {
            Some(_) if context.target_window()?.is_none() => {
                self.draw_still(context, origin)?;
                return Ok(());
            }
            Some(frame) => self.draw_live(context, &frame, origin)?,
            None => {
                for tile in self.strips.borrow().values() {
                    tile.draw(context, (origin.x, origin.y))?;
                }
            }
        }
        if self.unseen.replace(false) {
            self.report_seen();
        }
        Ok(())
    }

    fn fitted_place(&self) -> GdkRectangle {
        let mut place = self.logical(self.placed.get());
        let origin = self.area.widget().allocation();
        if origin.width > 1 && origin.height > 1 {
            let width = place.width.min(origin.width);
            let height = place.height.min(origin.height);
            place = GdkRectangle {
                x: place.x.clamp(0, origin.width - width),
                y: place.y.clamp(0, origin.height - height),
                width,
                height,
            };
        }
        place
    }

    /// Let the GPU scale the guest's buffer straight into the window.
    fn draw_live(
        &self,
        context: &WidgetDrawContext,
        frame: &DmabufFrame,
        origin: GdkRectangle,
    ) -> UiResult {
        let place = self.fitted_place();
        let area = PixelRect::new(
            (origin.x + place.x).into(),
            (origin.y + place.y).into(),
            place.width.max(0) as u32,
            place.height.max(0) as u32,
        )?;
        let radius = self.radius.get() as f32;
        let linear = self.area.linear_filter();
        if radius == 0.0 {
            context.paint_dmabuf(frame, area, linear)?;
        } else {
            context.paint_dmabuf_rounded(frame, area, [radius; 4], linear)?;
        }
        Ok(())
    }

    /// Draw a copy for a picture in memory, such as the one behind a dialog.
    fn draw_still(&self, context: &WidgetDrawContext, origin: GdkRectangle) -> UiResult {
        let Some(engine) = self.engine.borrow().upgrade() else {
            return Ok(());
        };

        for strip in engine.still() {
            let place = self.logical(strip.area);
            Tile::new(strip, place)?.draw(context, (origin.x, origin.y))?;
        }
        Ok(())
    }

    /// Let the guest continue once the window has sent this frame to the GPU.
    fn report_seen(&self) {
        if let Some(engine) = self.engine.borrow().upgrade() {
            engine.seen();
        }
    }
}

#[cfg(test)]
mod release_tests {
    use super::*;
    use crate::shortcut::{ALT, CONTROL};

    fn key(s: &Screen, code: u16, symbol: u32, state: u32, down: bool) -> bool {
        let payload = GdkEventPayload::Key {
            hardware_keycode: code + 8,
            keyval: symbol,
            state,
            time: 0,
            group: 0,
            is_modifier: false,
            text: Vec::new(),
        };
        s.event(
            &payload,
            if down {
                GdkEventType::KeyPress
            } else {
                GdkEventType::KeyRelease
            },
        )
    }

    #[test]
    fn windowed_frame_and_footer_stay_inside_the_slot() -> UiResult {
        let s = Screen::new()?;
        let pane = widgets::column(0);
        let panel = pane.widget();
        let row = widgets::row(8);
        let footer = row.widget();
        panel.show()?;
        footer.show()?;
        for (width, height) in [(1590, 1250), (1590, 887), (640, 490), (720, 818)] {
            let slot = GdkRectangle {x: 443, y: 201, width, height};
            let area = s.available(slot);
            for (w,h) in [(1920,1080), (640,480), (2560,720), (720,400)] {
                s.0.placed.set(picture::place(w, h, Target {
                    width: area.width as u32, height: area.height as u32,
                    step: 1, ..Target::default()
                }));
                s.allocate(slot, &panel, &footer)?;
                let frame = panel.allocation();
                let row = footer.allocation();
                assert_eq!(frame.y, slot.y);
                assert_eq!(row.x + row.width, frame.x + frame.width);
                assert_eq!(row.y, frame.y + frame.height + 12);
                assert!(row.y + row.height <= slot.y + slot.height);
                assert!((frame.width * h as i32 - frame.height * w as i32).abs() <= w as i32);
            }
        }
        s.0.fullscreen.set(true);
        let slot = GdkRectangle { x: 0, y: 0, width: 1920, height: 1080 };
        assert_eq!(s.available(slot), slot);

        // Fullscreen stretched text mode fills the entire slot edge-to-edge even when
        // fractional HiDPI snapping rounds `target` down by a physical pixel.
        let snapped_target = Target {
            width: 2399,
            height: 1349,
            radius: 0,
            step: 5,
            fill_text: true,
        };
        let placed = picture::place(720, 400, snapped_target);
        s.0.target.set(snapped_target);
        s.0.placed.set(placed);
        assert_eq!(s.frame(slot), slot);
        Ok(())
    }

    #[test]
    fn fitted_frame_tracks_resolution_and_scale_without_moving_its_input_origin() {
        let slot = GdkRectangle {
            x: 205,
            y: 208,
            width: 1060,
            height: 556,
        };
        let s = Screen::new().unwrap();
        assert_eq!(s.frame(slot), s.available(slot));
        for (width, height) in [
            (1920, 1080),
            (720, 400),
            (640, 480),
            (1080, 1920),
            (2560, 720),
        ] {
            for (above, below) in [(1, 1), (3, 2), (2, 1)] {
                let target = Target {
                    width: slot.width as u32 * above / below,
                    height: slot.height as u32 * above / below,
                    step: above,
                    ..Target::default()
                };
                let placed = picture::place(width, height, target);
                let frame = frame_bounds(slot, placed, (above, below));
                assert!(frame.x >= slot.x && frame.y >= slot.y);
                assert!(frame.width == slot.width || frame.height == slot.height);
                assert!(
                    (frame.width * height as i32 - frame.height * width as i32).abs()
                        <= width.max(height) as i32
                );
                if above == 1 {
                    s.0.placed.set(placed);
                    assert_eq!(s.guest_position(GdkEventPoint::default()), Some((0, 0)));
                    assert_eq!(
                        s.guest_position(GdkEventPoint {
                            x: f64::from(frame.width - 1),
                            y: f64::from(frame.height - 1)
                        }),
                        Some((COORDINATES, COORDINATES))
                    );
                    if (width, height) == (1920, 1080) {
                        assert_eq!(
                            (frame.x, frame.y, frame.width, frame.height),
                            (241, 208, 988, 556)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn start_and_focus_loss_require_a_fresh_click() {
        let s = Screen::new().unwrap();
        for _ in 0..2 {
            assert!(!key(&s, 30, 97, 0, true));
            assert!(!s.event(
                &GdkEventPayload::Motion {
                    pointer: Default::default(),
                    is_hint: false,
                },
                GdkEventType::MotionNotify
            ));
            assert!(!s.0.hovered.get());
            assert!(s.event(
                &GdkEventPayload::Button {
                    pointer: Default::default(),
                    button: PRIMARY,
                },
                GdkEventType::ButtonPress
            ));
            assert!(key(&s, 30, 97, 0, true));
            s.event(
                &GdkEventPayload::Focus { in_: false },
                GdkEventType::FocusChange,
            );
            assert!(s.0.held.borrow().is_empty());
            assert!(s.dragging().is_none());
        }
    }

    #[test]
    fn shortcut_releases_buttons_keys_and_drag_until_click() {
        let s = Screen::new().unwrap();
        let sent = Rc::new(RefCell::new(Vec::new()));
        let sink = sent.clone();
        *s.0.send.borrow_mut() = Some(Rc::new(move |input| sink.borrow_mut().push(input)));
        let button = |button| GdkEventPayload::Button {
            pointer: Default::default(),
            button,
        };
        for (number, _) in BUTTONS {
            assert!(s.event(&button(number), GdkEventType::ButtonPress));
        }
        assert!(s.dragging().is_some());
        assert!(key(&s, 29, keys::value::CONTROL_LEFT, 0, true));
        assert!(key(&s, 56, keys::value::ALT_LEFT, CONTROL, true));
        sent.borrow_mut().clear();
        assert!(key(&s, 33, keys::value::F, CONTROL | ALT, true));
        assert!(!s.0.hovered.get() && s.dragging().is_none());
        assert!(matches!(sent.borrow()[0], Input::Armed(false)));
        for (_, button) in BUTTONS {
            assert!(sent
                .borrow()
                .iter()
                .any(|x| matches!(x, Input::Button {button: b, down: false} if *b == button)));
        }
        for symbol in [keys::value::CONTROL_LEFT, keys::value::ALT_LEFT] {
            assert!(sent
                .borrow()
                .iter()
                .any(|x| matches!(x, Input::Key(k) if !k.down && k.symbol == symbol)));
        }
        assert_eq!(sent.borrow().len(), 8);
        let motion = GdkEventPayload::Motion {
            pointer: Default::default(),
            is_hint: false,
        };
        assert!(!s.event(&motion, GdkEventType::MotionNotify));
        assert!(!s.event(&button(1), GdkEventType::ButtonRelease));
        assert!(!key(&s, 30, 97, 0, true));
        assert!(!s.0.hovered.get());
        assert_eq!(sent.borrow().len(), 8);
        assert!(s.event(&button(1), GdkEventType::ButtonPress));
        assert!(s.0.hovered.get());
        assert!(key(&s, 30, 97, 0, true));
        assert!(matches!(sent.borrow().last(), Some(Input::Key(k)) if k.evdev == 30 && k.down));
    }

    #[test]
    fn plain_modifiers_and_ctrl_alt_g_do_not_release() {
        let s = Screen::new().unwrap();
        assert!(s.event(
            &GdkEventPayload::Button {
                pointer: Default::default(),
                button: PRIMARY,
            },
            GdkEventType::ButtonPress
        ));
        for g in [false, true] {
            key(&s, 29, keys::value::CONTROL_LEFT, 0, true);
            key(&s, 56, keys::value::ALT_LEFT, CONTROL, true);
            if g {
                key(&s, 34, 103, CONTROL | ALT, true);
                key(&s, 34, 103, CONTROL | ALT, false);
            }
            key(&s, 56, keys::value::ALT_LEFT, CONTROL | ALT, false);
            key(&s, 29, keys::value::CONTROL_LEFT, CONTROL, false);
            assert!(!s.0.released.get());
        }
    }

    #[test]
    fn oversized_placed_fits_inside_slot_and_surface_bounds() -> UiResult {
        let s = Screen::new()?;
        let slot = GdkRectangle {
            x: 292,
            y: 156,
            width: 1604,
            height: 810,
        };
        // Stale 3840x2160 fullscreen placement at 2x scale (1920x1080 logical) right after
        // leaving fullscreen must fit aspect-preserved inside the 1604x810 slot and never
        // draw or map pointer input outside `area`.
        let stale_fullscreen = Area {
            x: 0,
            y: 0,
            width: 3840,
            height: 2160,
        };
        let frame = frame_bounds(slot, stale_fullscreen, (2, 1));
        assert_eq!(
            frame,
            GdkRectangle {
                x: 292 + 82,
                y: 156,
                width: 1440,
                height: 810,
            }
        );

        s.0.placed.set(stale_fullscreen);
        s.0.area.widget().show()?;
        s.0.area.widget().size_allocate(frame)?;
        assert_eq!(
            s.0.fitted_place(),
            GdkRectangle {
                x: 0,
                y: 0,
                width: frame.width,
                height: frame.height,
            }
        );
        assert_eq!(
            s.guest_position(GdkEventPoint {
                x: f64::from(frame.width - 1),
                y: f64::from(frame.height - 1),
            }),
            Some((COORDINATES, COORDINATES))
        );
        Ok(())
    }
}
