//! Module: lightning.manager.pages.snapshots
//! Purpose: Take, restore and delete offline snapshots.
//! Created: 2026-12-25
//! Architecture: Snapshots copy whole disks, so every change needs the machine powered off.
use super::{note, rows};
use crate::{
    app::App,
    i18n::tr,
    icons::{Glyph, Ink},
    model::{snapshot_name, Request},
    state::Power,
    widgets::{self, Panel, UiResult},
};
use hextk::{widget_box::WidgetBox, widget_object::OwnedWidget};
use uuid::Uuid;

const BUTTON_GAP: i16 = 8;
const TRASH_ICON: u32 = 16;

pub fn fill(app: &App, page: &WidgetBox) -> UiResult {
    let Some(view) = app.current() else {
        return Ok(());
    };
    let id = view.machine.id;
    let stopped = Power::of(&view) == Power::Off;
    let head = widgets::row(BUTTON_GAP);
    widgets::grow(&head, widgets::label(tr("Snapshots"), "ql-h2")?)?;
    let take = widgets::button(
        Some(Glyph::Plus),
        tr("Take snapshot"),
        "ql-neutral ql-small",
    )?;
    take.widget().set_sensitive(stopped)?;
    let handle = app.clone();
    take.connect_clicked(move |_| ask_name(&handle, id))?;
    widgets::add_end(&head, take)?;
    widgets::add(page, head)?;
    note(
        page,
        if stopped {
            "Snapshots include every disk, firmware settings and TPM state. Restoring creates new disks and keeps the current ones."
        } else {
            "Shut down the machine to take, restore or delete snapshots."
        },
    )?;
    let Some(names) = app.read(|state| state.snapshots.clone()) else {
        app.request(Request::Snapshots(id));
        return Ok(());
    };

    if names.is_empty() {
        return note(page, "No snapshots yet.");
    }
    let lines = names
        .iter()
        .map(|name| row(app, id, name, stopped))
        .collect::<UiResult<Vec<_>>>()?;
    rows(page, lines)
}

fn row(app: &App, id: Uuid, name: &str, stopped: bool) -> UiResult<Panel> {
    let buttons = widgets::row(BUTTON_GAP);
    let restore = widgets::button(None, tr("Restore"), "ql-neutral ql-small")?;
    let delete = widgets::icon_button(
        Glyph::Trash,
        TRASH_ICON,
        Ink::Normal,
        tr("Delete snapshot"),
        "ql-round",
    )?;

    for (button, title, action, operation) in [
        (&restore, "Restore snapshot", "Restore", "restore"),
        (&delete, "Delete snapshot", "Delete snapshot", "delete"),
    ] {
        button.widget().set_sensitive(stopped)?;
        let app = app.clone();
        let name = name.to_owned();
        button.connect_clicked(move |_| {
            let target = app.clone();
            let name = name.clone();
            let detail = format!(
                "{name}\n\n{}",
                tr("This changes the selected snapshot or the VM's active disk configuration.")
            );
            app.confirm(title, &detail, action, move || {
                target.request(Request::Snapshot {
                    id,
                    name: name.clone(),
                    operation: operation.into(),
                });
            });
        })?;
    }
    widgets::add(&buttons, restore)?;
    widgets::add(&buttons, delete)?;
    widgets::setting(
        Some(Glyph::Snapshots),
        name,
        "",
        Some(OwnedWidget::new(buttons)),
    )
}

fn ask_name(app: &App, id: Uuid) {
    let target = app.clone();
    app.prompt("Take snapshot", "Name", "", "Take snapshot", move |name| {
        snapshot_name(&name).map_err(|error| error.to_string())?;
        target.request(Request::Snapshot {
            id,
            name,
            operation: "create".into(),
        });
        Ok(())
    });
}
