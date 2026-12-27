//! Module: lightning.manager.pages
//! Purpose: Fill the page below the tabs for the selected machine.
//! Created: 2026-12-25
//! Architecture: Each page is a function that adds rows to an empty column. Pages hold no state;
//! they read it from the App and send requests back through it.
mod applications;
pub(crate) mod audio;
pub mod controls;
mod settings;
mod snapshots;
pub mod tabs;
pub(crate) mod usb;

use crate::{
    app::App,
    i18n::tr,
    state::Tab,
    widgets::{self, Panel, UiResult},
};
use hextk::widget_box::WidgetBox;

const NOTE_CHARACTERS: i32 = 90;

pub fn fill(app: &App, page: &WidgetBox, tab: Tab) -> UiResult {
    if app.current().is_none() {
        return note(page, "Create a virtual machine or open one to begin.");
    }
    match tab {
        Tab::Display => Ok(()),
        Tab::Usb => usb::fill(app, page),
        Tab::Applications => applications::fill(app, page),
        Tab::Snapshots => snapshots::fill(app, page),
        Tab::Settings => settings::fill(app, page),
    }
}

fn heading(page: &WidgetBox, text: &str) -> UiResult {
    widgets::add(page, widgets::label(tr(text), "ql-h2")?)
}

/// Explanatory text under a heading.
fn note(page: &WidgetBox, text: &str) -> UiResult {
    let label = widgets::paragraph(tr(text), "ql-dim", NOTE_CHARACTERS)?;
    widgets::margins(&label, [0, 8, 0, 12])?;
    widgets::add(page, label)
}

/// Add rows, leaving the rule off the last one.
fn rows(page: &WidgetBox, rows: Vec<Panel>) -> UiResult {
    if let Some(last) = rows.last() {
        widgets::style(last, "last")?;
    }
    for row in rows {
        widgets::add(page, row)?;
    }
    Ok(())
}
