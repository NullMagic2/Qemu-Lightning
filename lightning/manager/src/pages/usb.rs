//! Module: lightning.manager.pages.usb
//! Purpose: Connect host USB devices to the selected machine.
//! Created: 2026-12-25
//! Architecture: A running guest captures or releases at once; a stopped one saves the choice
//! for its next start. The list is asked for when the page opens.
use super::{heading, note, rows};
use crate::{
    app::App,
    i18n::tr,
    icons::Glyph,
    model::{usb_id, Request, UsbDevice},
    state::UsbList,
    widgets::{self, Panel, UiResult},
};
use hextk::{
    switch::{Switch, SwitchChangeKind},
    widget_box::WidgetBox,
    widget_object::OwnedWidget,
};

pub fn fill(app: &App, page: &WidgetBox) -> UiResult {
    heading(page, "USB devices")?;
    note(page, "Connect devices to this machine.")?;
    let Some(list) = app.read(|state| state.usb.clone()) else {
        if let Some(view) = app.current() {
            app.request(Request::UsbDevices(view.machine.id));
        }
        return note(page, "Loading devices…");
    };
    // Devices saved earlier stay listed while unplugged, so they can still be removed.
    let mut devices = list.devices.clone();

    for saved in &list.machine.usb_devices {
        if !devices.iter().any(|device| usb_id(device) == usb_id(saved)) {
            devices.push(saved.clone());
        }
    }
    if devices.is_empty() {
        return note(page, "No USB devices found.");
    }
    let lines = devices
        .into_iter()
        .map(|device| row(app, &list, device))
        .collect::<UiResult<Vec<_>>>()?;
    rows(page, lines)
}

fn row(app: &App, list: &UsbList, device: UsbDevice) -> UiResult<Panel> {
    let attached = list
        .machine
        .usb_devices
        .iter()
        .any(|saved| usb_id(saved) == usb_id(&device));
    let detail = format!(
        "{:04x}:{:04x} · bus {} / {}",
        device.vendor, device.product, device.bus, device.address
    );
    let reserved = list.reserved.contains(&usb_id(&device));
    let detail = if reserved {
        format!("{detail} · {}", tr("Reserved for host input"))
    } else {
        detail
    };
    let control = if reserved && !attached {
        None
    } else {
        // Allow a saved keyboard or pointer to be deselected on older profiles.
        let toggle = Switch::new();
        toggle.set_active(attached)?;
        widgets::name(&toggle, &device.name)?;
        let app = app.clone();
        let id = list.machine.id;
        let target = device.clone();
        connect_toggle(&toggle, move |capture| {
            app.request(Request::CaptureUsb {
                id,
                device: target.clone(),
                capture,
            });
        });
        Some(OwnedWidget::new(toggle))
    };
    widgets::setting(
        Some(Glyph::Usb),
        if device.name.is_empty() {
            tr("USB devices")
        } else {
            &device.name
        },
        &detail,
        control,
    )
}

// HexTk also emits visual, animation and destruction notifications. Rebuilding
// or leaving this page must never change a machine's startup selections.
fn connect_toggle(toggle: &Switch, set: impl Fn(bool) + 'static) {
    toggle.on_changed(move |change| {
        if change.kind == SwitchChangeKind::Active {
            set(change.current.active);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    #[test]
    fn rebuilding_a_usb_row_does_not_capture_or_release() {
        let changes = Rc::new(RefCell::new(Vec::new()));
        for clicked in [false, true] {
            let toggle = Switch::new();
            toggle.set_active(true).unwrap();
            let log = changes.clone();
            connect_toggle(&toggle, move |active| log.borrow_mut().push(active));
            if clicked {
                toggle.set_active(false).unwrap();
            }
            toggle.widget().destroy();
            assert_eq!(changes.borrow().len(), usize::from(clicked));
        }
        assert_eq!(&*changes.borrow(), &[false]);
    }
}
