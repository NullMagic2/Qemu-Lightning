//! Module: lightning.manager.sidebar
//! Purpose: Search, list, open and create virtual machines.
//! Created: 2026-12-25
//! Architecture: Rows are rebuilt only when a name, state, selection or the search text changes.
use crate::{
    app::App,
    i18n::tr,
    icons::Glyph,
    layers,
    state::Power,
    widgets::{self, Panel, UiResult},
};
use hextk::{
    widget_box::WidgetBox, widget_layout::WidgetLayoutAxis, widget_object::OwnedWidget, Button,
    SearchEntry,
};
use std::cell::RefCell;

const MIN_WIDTH: i32 = 160;
const WIDTH: i32 = 280;
const COMPACT_WIDTH: i32 = 205;
const COMPACT_BELOW: i32 = 850;
pub const MIN_MAIN_WIDTH: i32 = 420;
const ROW_GAP: i16 = 2;
const ITEM_GAP: i16 = 16;
const FOOTER_GAP: i16 = 8;
const NAME_LIMIT: usize = 200;

pub struct Sidebar {
    frame: Panel,
    list: WidgetBox,
    key: RefCell<String>,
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
        frame.widget().set_size_request(MIN_WIDTH, -1);
        layers::show_through(app, &scroll, vec![("ql-side", frame.widget())])?;
        Ok(Self {
            frame,
            list,
            key: RefCell::default(),
        })
    }

    pub fn widget(&self) -> Panel {
        self.frame.clone()
    }

    pub fn width(app: &App) -> i32 {
        // Paned clamps to the children's minimums when it has a real allocation.
        app.sidebar_width().unwrap_or_else(|| {
            if (2..COMPACT_BELOW).contains(&app.window().widget().allocation().width) {
                COMPACT_WIDTH
            } else {
                WIDTH
            }
        })
    }

    pub fn render(&self, app: &App) -> UiResult {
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

fn search(app: &App) -> UiResult<SearchEntry> {
    let search = widgets::search(tr("Search machines"))?;
    let entry = search.entry();
    entry.set_text(&app.read(|state| state.query.clone()))?;
    let handle = app.clone();
    let field = entry.downgrade();
    entry.widget().connect_notify(Some("text"), move |_| {
        if let Some(field) = field.upgrade() {
            let text = field.get_text().unwrap_or_default();
            handle.update(|state| state.query = text);
        }
    });
    let handle = app.clone();
    entry.connect_activate(move |_| {
        handle.update(|state| {
            if let Some(id) = state.listed().first().map(|view| view.machine.id) {
                state.select(id);
            }
        });
    });
    Ok(search)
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
