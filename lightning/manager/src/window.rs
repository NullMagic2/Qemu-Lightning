//! Module: lightning.manager.window
//! Purpose: Lay out the title bar, library, tabs and pages of the manager window.
//! Created: 2026-12-25
//! Architecture: Built once per language. Each render compares a small key with the last one, so
//! an unchanged part of the window is never rebuilt while the backend is polled.
use crate::{
    app::App,
    corners, layers,
    pages::{self, tabs::Tabs},
    sidebar::Sidebar,
    state::{Power, State, Tab},
    titlebar,
    widgets::{self, Panel, UiResult},
};
use hextk::{
    gdk_desktop::{GdkCursor, GdkCursorTheme},
    gdk_event::{GdkEventMask, GdkEventPayload, GdkEventType},
    signal::HandlerId,
    widget::WidgetState,
    widget_box::WidgetBox,
    widget_layout::{WidgetAlignment, WidgetLayoutAxis},
    widget_object::OwnedWidget,
    Label,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Instant,
};

const MAIN_GAP: i16 = 20;
const TITLE_GAP: i16 = 19;
const CONTROL_GAP: i16 = 13;
const DIVIDER_WIDTH: i32 = 6;
const PRIMARY_BUTTON: u32 = 1;
mod sizing;
use sizing::{Geometry, Toolbar};

pub struct Shell {
    head: WidgetState,
    side: Sidebar,
    divider: WidgetState,
    divider_win: (WidgetState, HandlerId),
    main: Panel,
    title_slot: WidgetState,
    title: WidgetBox,
    toolbar: Rc<Cell<Toolbar>>,
    geometry: Cell<Option<Geometry>>,
    settled: Cell<Option<Geometry>>,
    changed: Cell<Option<Instant>>,
    progress: Label,
    progress_text: RefCell<String>,
    tabs: Tabs,
    controls: WidgetBox,
    controls_key: RefCell<String>,
    /// The display, then the scrolled page of the other tabs.
    shown: [WidgetState; 2],
    page: WidgetBox,
    page_key: RefCell<String>,
    expanded: Cell<bool>,
}

impl Shell {
    pub fn build(app: &App) -> UiResult<Self> {
        let progress = widgets::label("", "")?;
        progress.set_xalign(0.5);
        let head = titlebar::build(app, &progress)?;
        let head_widget = OwnedWidget::new(head.clone());
        head_widget.show_all()?;
        app.window().set_titlebar(Some(&head_widget))?;

        let side = Sidebar::build(app)?;
        let tabs = Tabs::build(app)?;
        let controls = widgets::row(CONTROL_GAP);
        let title = widgets::row(TITLE_GAP);
        widgets::grow(&title, tabs.widget())?;
        widgets::add(&title, controls.clone())?;

        let page = widgets::column(0);
        let framed = widgets::panel(page.clone(), "ql-page")?;
        widgets::align(&framed, WidgetLayoutAxis::Vertical, WidgetAlignment::Start)?;
        let scroll = widgets::scrolled(framed)?;
        let display = app.display().detached()?;
        let shown = [display.widget_state(), scroll.widget().clone()];

        let content = widgets::column(MAIN_GAP);
        // Allocate inside a full-width slot. Margins or width requests on the
        // toolbar itself would otherwise constrain the next window resize.
        let title_slot = widgets::column(0);
        widgets::grow(&title_slot, title.clone())?;
        widgets::add(&content, title_slot.clone())?;
        let toolbar = Rc::new(Cell::new(Toolbar::default()));
        let row = title.widget();
        let layout = toolbar.clone();
        title_slot.widget().connect_size_allocate(move |area| {
            widgets::report(row.size_allocate(layout.get().bounds(*area)).map_err(Into::into));
        })?;
        content.pack_start(display, true, true, 0)?;
        widgets::grow(&content, scroll.clone())?;
        let main = widgets::panel(content, "ql-main")?;
        layers::show_through(app, &scroll, Vec::new())?;
        let (divider, divider_win) = build_divider(app, &side)?;
        let body = widgets::row(0);
        widgets::add(&body, side.widget())?;
        widgets::add(&body, divider.clone())?;
        widgets::grow(&body, main.clone())?;
        let body = OwnedWidget::new(body);
        body.show_all()?;
        replace_content(app, &body)?;

        let shell = Self {
            head: head.widget(),
            side,
            divider: divider.widget(),
            divider_win,
            main,
            title_slot: title_slot.widget(),
            title,
            toolbar,
            geometry: Cell::new(None),
            settled: Cell::new(None),
            changed: Cell::new(None),
            progress,
            progress_text: RefCell::default(),
            tabs,
            controls,
            controls_key: RefCell::default(),
            shown,
            page,
            page_key: RefCell::default(),
            expanded: Cell::new(false),
        };

        Ok(shell)
    }

    pub fn render(&self, app: &App) -> UiResult {
        let layout = self.toolbar.get();
        let width = layout.bounds(self.title_slot.allocation()).width;
        let filled = corners::radius(app.window()) == 0;
        widgets::set_class(&app.window().widget(), "filled", filled)?;
        let power = app.current().map(|view| Power::of(&view));
        let (tab, expanded) = app.read(|state| (state.tab, state.expanded));
        self.side.render(app)?;
        let controls = power.is_some_and(|p| !matches!(p, Power::Off | Power::Stopping));
        let text = width >= 820;
        let compact = width < 700;
        widgets::set_class(&self.title.widget(), "ql-compact", compact)?;
        self.title.set_spacing((width / 54).clamp(6, 22) as i16);
        self.controls.set_spacing((width / 80).clamp(4, 16) as i16);
        let control_width = if controls { Toolbar::controls(width) } else { -1 };
        self.controls.widget().set_size_request(control_width, -1);
        self.tabs.render(tab, width >= if controls { 700 } else { 570 })?;
        self.render_controls(app, power, text)?;
        let bounds = layout.bounds(self.title_slot.allocation());
        if bounds.width > 0 && bounds.height > 0 && self.title.widget().allocation() != bounds {
            self.title.widget().size_allocate(bounds)?;
            self.title_slot.queue_draw()?;
        }
        self.render_expanded(app, expanded)?;
        app.display().render(app, power, expanded)?;

        let [display, page] = &self.shown;
        app.display().set_visible(tab == Tab::Display);
        widgets::set_shown(display, tab == Tab::Display)?;
        widgets::set_shown(page, tab != Tab::Display)?;
        if tab != Tab::Display {
            self.render_page(app, tab)?;
        }
        Ok(())
    }

    fn render_controls(&self, app: &App, power: Option<Power>, text: bool) -> UiResult {
        let key = format!("{power:?}{text}");

        if self.controls_key.replace(key.clone()) == key {
            return Ok(());
        }
        widgets::clear(&self.controls)?;

        let shown = power.is_some_and(|power| !matches!(power, Power::Off | Power::Stopping));
        if let Some(power) = power.filter(|power| !matches!(power, Power::Off | Power::Stopping)) {
            pages::controls::fill(app, &self.controls, power, text)?;
        }
        OwnedWidget::new(self.controls.clone()).show_all()?;
        widgets::set_shown(&self.controls.widget(), shown)?;
        self.title_slot.queue_resize()?;
        self.title_slot.queue_draw()?;
        Ok(())
    }

    fn render_expanded(&self, app: &App, expanded: bool) -> UiResult {
        if self.expanded.replace(expanded) == expanded {
            return Ok(());
        }
        widgets::set_shown(&self.head, !expanded)?;
        widgets::set_shown(&self.side.widget().widget(), !expanded)?;
        widgets::set_shown(&self.divider, !expanded)?;
        widgets::set_shown(&self.title_slot, !expanded)?;
        widgets::set_class(&self.main.widget(), "expanded", expanded)?;
        self.main.widget().queue_resize()?;
        app.window().widget().queue_draw()?;
        Ok(())
    }

    fn render_page(&self, app: &App, tab: Tab) -> UiResult {
        let key = app.read(|state| page_key(app, state, tab));

        if *self.page_key.borrow() == key {
            return Ok(());
        }
        widgets::clear(&self.page)?;
        pages::fill(app, &self.page, tab)?;
        OwnedWidget::new(self.page.clone()).show_all()?;
        self.shown[1].queue_resize()?;
        self.shown[1].queue_draw()?;
        self.page_key.replace(key);
        Ok(())
    }
}

/// Everything a page shows, as text. A new key means the page must be filled again.
fn page_key(app: &App, state: &State, tab: Tab) -> String {
    let machine = state
        .current()
        .map(|view| format!("{:?}{}{}", view.machine, view.state, view.details));
    match tab {
        Tab::Settings => format!(
            "{tab:?}{machine:?}{:?}",
            (state.remote, state.audio_open, state.advanced_audio_open,
             crate::shortcut::current(), crate::shortcut::release())
        ),
        Tab::Usb => format!("{tab:?}{machine:?}{:?}", state.usb),
        Tab::Snapshots => format!("{tab:?}{machine:?}{:?}", state.snapshots),
        Tab::Applications => format!("{tab:?}{machine:?}{:?}{}",
            state.current().map(|view| view.owned), app.seamless().signature()),
        _ => format!(
            "{tab:?}{machine:?}{}{:?}",
            state.remote,
            (crate::shortcut::current(), crate::shortcut::release())
        ),
    }
}

/// The page is the overlay's main child; dialogs are its other children and stay on top.
fn replace_content(app: &App, body: &OwnedWidget) -> UiResult {
    app.set_main_content(body)
}

impl Drop for Shell {
    fn drop(&mut self) {
        self.divider_win.0.disconnect_event(self.divider_win.1);
    }
}

/// Windowless resize handle between the sidebar and main area, preserving the window gradient.
fn build_divider(app: &App, side: &Sidebar) -> UiResult<(Panel, (WidgetState, HandlerId))> {
    let divider = widgets::empty_panel()?;
    widgets::style(&divider, "ql-divider")?;
    divider.widget().set_size_request(DIVIDER_WIDTH, -1);
    divider
        .widget()
        .set_expand(WidgetLayoutAxis::Horizontal, false)?;
    divider
        .widget()
        .set_expand(WidgetLayoutAxis::Vertical, true)?;
    let handle_widget = divider.widget();
    widgets::listen(
        &handle_widget,
        &[
            widgets::interest::ENTER_NOTIFY,
            widgets::interest::LEAVE_NOTIFY,
            GdkEventMask::BUTTON_PRESS,
            GdkEventMask::BUTTON_RELEASE,
            GdkEventMask::POINTER_MOTION,
        ],
    )?;

    let dragging = Rc::new(Cell::new(false));
    let hovered = Rc::new(Cell::new(false));

    let set_resize_cursor = |app: &App, active: bool| {
        let Some(window) = app.window().widget().get_window() else {
            return;
        };
        let cursor = if active {
            app.window()
                .widget()
                .get_display()
                .ok()
                .and_then(|display| {
                    GdkCursor::new_from_name(&display, "col-resize", &GdkCursorTheme::default())
                        .ok()
                })
        } else {
            None
        };
        app.context().spawn_local(async move {
            widgets::report(window.set_cursor(cursor.as_ref()).await.map_err(Into::into));
        });
    };

    let (app_ev, div_ev, drag_ev, hov_ev) = (
        app.clone(),
        handle_widget.clone(),
        dragging.clone(),
        hovered.clone(),
    );
    handle_widget.connect_event(move |event| {
        match event.event.get_event_type() {
            GdkEventType::EnterNotify => {
                hov_ev.set(true);
                widgets::report(widgets::set_class(&div_ev, "active", true));
                set_resize_cursor(&app_ev, true);
            }
            GdkEventType::LeaveNotify => {
                hov_ev.set(false);
                if !drag_ev.get() {
                    widgets::report(widgets::set_class(&div_ev, "active", false));
                    set_resize_cursor(&app_ev, false);
                }
            }
            GdkEventType::ButtonPress => {
                if let GdkEventPayload::Button { button, .. } = event.event.payload() {
                    if *button == PRIMARY_BUTTON {
                        drag_ev.set(true);
                        widgets::report(widgets::set_class(&div_ev, "active", true));
                        set_resize_cursor(&app_ev, true);
                        return true;
                    }
                }
            }
            GdkEventType::ButtonRelease => {
                if drag_ev.replace(false) {
                    if !hov_ev.get() {
                        widgets::report(widgets::set_class(&div_ev, "active", false));
                        set_resize_cursor(&app_ev, false);
                    }
                    return true;
                }
            }
            _ => {}
        }
        false
    })?;

    // Track motion and release on the toplevel window so fast drags never slip off the 6 px handle.
    let win_widget = app.window().widget();
    if !win_widget.get_realized() {
        widgets::listen(
            &win_widget,
            &[GdkEventMask::POINTER_MOTION, GdkEventMask::BUTTON_RELEASE],
        )?;
    }
    let (app_win, side_win, div_win, drag_win, hov_win) = (
        app.clone(),
        side.widget(),
        handle_widget.clone(),
        dragging,
        hovered,
    );
    let win_handler = win_widget.connect_event(move |event| {
        if !drag_win.get() {
            return false;
        }
        match event.event.get_event_type() {
            GdkEventType::MotionNotify => {
                if let GdkEventPayload::Motion { pointer, .. } = event.event.payload() {
                    let window_width = app_win.window().widget().allocation().width;
                    let desired = pointer.position.x.round() as i32 - DIVIDER_WIDTH / 2;
                    let clamped = if window_width > 0 {
                        Sidebar::clamp_width(window_width, desired)
                    } else {
                        desired.max(crate::sidebar::MIN_WIDTH)
                    };
                    app_win.set_sidebar_width(clamped);
                    side_win.widget().set_size_request(clamped, -1);
                    widgets::report(side_win.widget().queue_resize().map_err(Into::into));
                    return true;
                }
            }
            GdkEventType::ButtonRelease => {
                drag_win.set(false);
                if !hov_win.get() {
                    widgets::report(widgets::set_class(&div_win, "active", false));
                    set_resize_cursor(&app_win, false);
                }
                return true;
            }
            _ => {}
        }
        false
    })?;

    Ok((divider, (win_widget, win_handler)))
}
