//! Module: lightning.manager.pages.applications
//! Purpose: Open guest applications in their own windows on the host desktop.
//! Created: 2026-12-25
//! Architecture: The page lists what the guest helper reports; seamless.rs owns the windows.
use super::{controls, heading, note, rows};
use crate::{
    app::App,
    i18n::tr,
    icons::Glyph,
    model::Request,
    state::Power,
    widgets::{self, UiResult},
};
use hextk::{
    widget_box::WidgetBox,
    widget_layout::{WidgetAlignment, WidgetLayoutAxis},
    widget_object::OwnedWidget,
};

pub fn fill(app: &App, page: &WidgetBox) -> UiResult {
    heading(page, "Applications")?;
    let Some(view) = app.current() else {
        return Ok(());
    };
    let power = app.read(|state| state.power_of(&view));

    if !view.user_owned {
        return note(page, "This virtual machine belongs to another user.");
    }
    if power != Power::Running {
        note(page, "Start the machine to open applications.")?;
        let start = controls::toggle(app, power, true)?;
        widgets::align(&start, WidgetLayoutAxis::Horizontal, WidgetAlignment::Start)?;
        return widgets::add(page, start);
    }
    if app.read(|state| state.remote) {
        return note(
            page,
            "Applications are available for machines on this computer.",
        );
    }
    if !view.owned {
        return note(page, "Guest tools are managed by the Qemu-Lightning window that started this VM.");
    }
    if !view.machine.file_transfers {
        note(
            page,
            "Install the guest tools to show Windows applications on this desktop.",
        )?;
        let install = widgets::button(None, tr("Attach guest tools"), "ql-berry")?;
        widgets::align(
            &install,
            WidgetLayoutAxis::Horizontal,
            WidgetAlignment::Start,
        )?;
        let app = app.clone();
        install.connect_clicked(move |_| app.request(Request::SetupTransfers(view.machine.id)))?;
        return widgets::add(page, install);
    }
    app.seamless().open(view.machine.id);
    note(
        page,
        "Open apps in Windows, then enable the ones to show on Linux.",
    )?;
    let status = app.seamless().status();
    let mut lines = Vec::new();

    for entry in app.seamless().entries() {
        let (caption, look) = if entry.shared {
            ("Stop sharing", "ql-neutral ql-small")
        } else {
            ("Open", "ql-berry ql-small")
        };
        let button = widgets::button(None, tr(caption), look)?;
        button.widget().set_sensitive(entry.available)?;
        let handle = app.clone();
        let application = entry.application.clone();
        button.connect_clicked(move |_| {
            handle.seamless().share(&application, !entry.shared);
        })?;
        lines.push(widgets::setting(
            Some(Glyph::Apps),
            &entry.title,
            &entry.application,
            Some(OwnedWidget::new(button)),
        )?);
    }
    rows(page, lines)?;
    note(page, &status)
}
