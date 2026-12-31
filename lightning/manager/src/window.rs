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
    paned::PanedChangeKind,
    widget::WidgetState,
    widget_box::WidgetBox,
    widget_layout::{WidgetAlignment, WidgetLayoutAxis},
    widget_object::OwnedWidget,
    Paned,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Instant,
};

const MAIN_GAP: i16 = 14;
const TITLE_GAP: i16 = 19;
const CONTROL_GAP: i16 = 13;
mod sizing;
use sizing::{Geometry, Toolbar};

pub struct Shell {
    head: WidgetState,
    side: Sidebar,
    split: Paned,
    content: WidgetBox,
    main: Panel,
    title_slot: WidgetState,
    title: WidgetBox,
    toolbar: Rc<Cell<Toolbar>>,
    toolbar_state: Cell<Option<(i32, bool)>>,
    geometry: Cell<Option<Geometry>>,
    settled: Cell<Option<Geometry>>,
    changed: Cell<Option<Instant>>,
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
        let head = titlebar::build(app)?;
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
        let main = widgets::panel(content.clone(), "ql-main")?;
        layers::show_through(app, &scroll, Vec::new())?;
        layers::show_pane(app, &side.widget().widget(), false)?;
        layers::show_pane(app, &main.widget(), true)?;
        let split = Paned::horizontal();
        let first = split.add_first(OwnedWidget::new(side.widget()))?;
        split.set_child_property(first, "shrink", false)?;
        let second = split.add_second(OwnedWidget::new(main.clone()))?;
        main.widget().set_size_request(crate::sidebar::MIN_MAIN_WIDTH, -1);
        split.set_child_property(second, "shrink", false)?;
        split.set_position(Sidebar::width(app));
        let handle = app.clone();
        split.connect_changed(move |change| {
            if change.kind == PanedChangeKind::PositionChanged {
                let position = change.after.history.position;
                if position != Sidebar::width(&handle) {
                    handle.set_sidebar_width(position);
                }
            }
        });
        let body = OwnedWidget::new(split.clone());
        body.show_all()?;
        app.set_main_content(&body)?;

        let shell = Self {
            head: head.widget(),
            side,
            split,
            content,
            main,
            title_slot: title_slot.widget(),
            title,
            toolbar,
            toolbar_state: Cell::new(None),
            geometry: Cell::new(None),
            settled: Cell::new(None),
            changed: Cell::new(None),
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
        let (tab, expanded, power) = app.read(|state| {
            (
                state.tab,
                state.expanded,
                state.current().map(|view| state.power_of(view)),
            )
        });
        let filled = (expanded && app.is_fullscreen()) || corners::radius(app.window()) == 0;
        widgets::set_class(&app.window().widget(), "filled", filled)?;
        if !expanded && app.sidebar_width().is_none() {
            let width = Sidebar::width(app);
            if self.split.position() != width {
                self.split.set_position(width);
            }
        }
        self.side.render(app)?;
        let controls = power.is_some_and(|p| !matches!(p, Power::Off | Power::Stopping));
        let text = width >= 820;
        if self.toolbar_state.replace(Some((width, controls))) != Some((width, controls)) {
            let compact = width < 700;
            widgets::set_class(&self.title.widget(), "ql-compact", compact)?;
            self.title.set_spacing((width / 54).clamp(6, 22) as i16);
            self.controls.set_spacing((width / 80).clamp(4, 16) as i16);
            let control_width = if controls { Toolbar::controls(width) } else { -1 };
            self.controls.widget().set_size_request(control_width, -1);
        }
        self.tabs.render(tab, width >= if controls { 700 } else { 570 })?;
        self.render_controls(app, power, text)?;
        let bounds = layout.bounds(self.title_slot.allocation());
        if bounds.width > 0 && bounds.height > 0 && self.title.widget().allocation() != bounds {
            self.title.widget().size_allocate(bounds)?;
            self.title_slot.queue_draw()?;
        }
        self.render_expanded(expanded)?;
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
        Ok(())
    }

    fn render_expanded(&self, expanded: bool) -> UiResult {
        if self.expanded.replace(expanded) == expanded {
            return Ok(());
        }
        self.content.set_spacing(if expanded { 0 } else { MAIN_GAP });
        widgets::set_shown(&self.head, !expanded)?;
        widgets::set_shown(&self.side.widget().widget(), !expanded)?;
        widgets::set_shown(&self.title_slot, !expanded)?;
        widgets::set_class(&self.main.widget(), "expanded", expanded)?;
        self.main.widget().queue_resize()?;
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
        Tab::Usb => format!(
            "{tab:?}{machine:?}{:?}",
            (&state.usb, &state.usb_pending, state.usb_art_revision, pages::usb::layout(app))
        ),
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
