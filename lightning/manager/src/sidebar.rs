//! Module: lightning.manager.sidebar
//! Purpose: Search, list, open and create virtual machines.
//! Created: 2026-12-25
//! Architecture: Rows are rebuilt only when a name, state, selection or the search text changes.
use crate::{
    app::App,
    i18n::tr,
    icons::{self, Glyph, Ink},
    layers,
    state::Power,
    widgets::{self, Panel, UiResult},
};
use hextk::{
    entry::Entry, widget_box::WidgetBox, widget_layout::WidgetLayoutAxis,
    widget_object::OwnedWidget, Button,
};
use std::cell::{Cell, RefCell};

pub const MIN_WIDTH: i32 = 160;
const WIDTH: i32 = 280;
const COMPACT_WIDTH: i32 = 205;
const COMPACT_BELOW: i32 = 850;
const MIN_MAIN_WIDTH: i32 = 420;
const ROW_GAP: i16 = 2;
const ITEM_GAP: i16 = 16;
const SEARCH_GAP: i16 = 12;
const FOOTER_GAP: i16 = 8;
const NAME_LIMIT: usize = 200;

pub struct Sidebar {
    frame: Panel,
    list: WidgetBox,
    key: RefCell<String>,
    last_width: Cell<i32>,
}

impl Sidebar {
    pub fn build(app: &App) -> UiResult<Self> {
        let column = widgets::column(0);
        widgets::add(&column, search(app)?)?;
        let heading = widgets::label(tr("Virtual machines"), "ql-h2")?;
        widgets::margins(&heading, [4, 29, 9, 16])?;
        widgets::add(&column, heading)?;
        let list = widgets::column(ROW_GAP);
        let scroll = widgets::scrolled(list.clone())?;
        widgets::grow(&column, scroll.clone())?;
        widgets::add(&column, footer(app)?)?;
        let frame = widgets::panel(column, "ql-side")?;
        let initial = app.sidebar_width().unwrap_or(WIDTH).max(MIN_WIDTH);
        frame.widget().set_size_request(initial, -1);
        // The rows expand inside the library; the library itself keeps its chosen width.
        frame
            .widget()
            .set_expand(WidgetLayoutAxis::Horizontal, false)?;
        layers::show_through(app, &scroll, vec![("ql-side", frame.widget())])?;
        Ok(Self {
            frame,
            list,
            key: RefCell::default(),
            last_width: Cell::new(initial),
        })
    }

    pub fn widget(&self) -> Panel {
        self.frame.clone()
    }

    pub fn clamp_width(window_width: i32, desired: i32) -> i32 {
        let max_width = (window_width - MIN_MAIN_WIDTH).max(MIN_WIDTH);
        desired.clamp(MIN_WIDTH, max_width)
    }

    pub fn render(&self, app: &App) -> UiResult {
        let window_width = app.window().widget().allocation().width;
        let width = match app.sidebar_width() {
            Some(custom) if window_width > 0 => Self::clamp_width(window_width, custom),
            Some(custom) => custom.max(MIN_WIDTH),
            None if window_width > 0 && window_width < COMPACT_BELOW => COMPACT_WIDTH,
            None => WIDTH,
        };
        if self.last_width.replace(width) != width {
            self.frame.widget().set_size_request(width, -1);
        }
        let rows: Vec<_> = app.read(|state| {
            state
                .listed()
                .into_iter()
                .map(|view| {
                    let id = view.machine.id;
                    (
                        id,
                        view.machine.name.clone(),
                        state.power_of(view),
                        state.selected == Some(id),
                    )
                })
                .collect()
        });
        let key = format!("{rows:?}");

        if self.key.replace(key.clone()) == key {
            return Ok(());
        }
        widgets::clear(&self.list)?;

        if rows.is_empty() {
            let empty = widgets::paragraph(tr("No machines found"), "ql-dim", 26)?;
            widgets::margins(&empty, [10, 10, 10, 10])?;
            widgets::add(&self.list, empty)?;
        }
        for (id, name, power, selected) in rows {
            let button = item(&name, power, selected)?;
            let app = app.clone();
            button.connect_clicked(move |_| app.update(|state| state.select(id)))?;
            widgets::add(&self.list, button)?;
        }
        OwnedWidget::new(self.list.clone()).show_all()?;
        Ok(())
    }
}

fn item(name: &str, power: Power, selected: bool) -> UiResult<Button> {
    let line = widgets::row(ITEM_GAP);
    let dot = widgets::empty_panel()?;
    widgets::style(&dot, &format!("ql-dot {}", power.class()))?;
    widgets::center(&dot)?;
    widgets::add(&line, dot)?;
    let shown: String = name.chars().take(NAME_LIMIT).collect();
    widgets::grow(&line, widgets::label(&shown, "")?)?;
    // Expanding content fills the button, so a long name ends with an ellipsis.
    line.widget()
        .set_expand(WidgetLayoutAxis::Horizontal, true)?;
    let button = Button::new_empty();
    button.set_child(Some(&OwnedWidget::new(line)))?;
    widgets::style(
        &button,
        if selected {
            "ql-item selected"
        } else {
            "ql-item"
        },
    )?;
    widgets::name(&button, &format!("{name} · {}", tr(power.title())))?;
    Ok(button)
}

fn search(app: &App) -> UiResult<Panel> {
    let line = widgets::row(SEARCH_GAP);
    let glass = icons::glyph(Glyph::Search, icons::SIZE, Ink::Dim)?;
    widgets::center(&glass)?;
    widgets::add(&line, glass)?;
    let entry = Entry::new(&app.read(|state| state.query.clone()))?;
    entry.set_placeholder_text(Some(tr("Search machines")))?;
    entry.set_has_frame(false);
    widgets::name(&entry, tr("Search machines"))?;
    let handle = app.clone();
    let field = entry.clone();
    entry.widget().connect_notify(Some("text"), move |_| {
        let text = field.get_text().unwrap_or_default();
        handle.update(|state| state.query = text);
    });
    let handle = app.clone();
    entry.connect_activate(move |_| {
        handle.update(|state| {
            if let Some(id) = state.listed().first().map(|view| view.machine.id) {
                state.select(id);
            }
        });
    });
    widgets::grow(&line, entry)?;
    widgets::panel(line, "ql-search")
}

fn footer(app: &App) -> UiResult<WidgetBox> {
    let line = widgets::row(FOOTER_GAP);
    line.set_homogeneous(true)?;
    let open = widgets::button(Some(Glyph::Folder), tr("Open…"), "ql-neutral ql-foot")?;
    let new = widgets::button(Some(Glyph::Plus), tr("New"), "ql-berry ql-foot")?;
    let handle = app.clone();
    open.connect_clicked(move |_| handle.open_machine())?;
    let handle = app.clone();
    new.connect_clicked(move |_| handle.new_machine())?;
    widgets::grow(&line, open)?;
    widgets::grow(&line, new)?;
    widgets::margins(&line, [0, 14, 0, 0])?;
    Ok(line)
}
