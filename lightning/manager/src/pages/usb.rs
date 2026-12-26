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
use hextk::{switch::Switch, widget_box::WidgetBox, widget_object::OwnedWidget};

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
    let toggle = Switch::new();
    toggle.set_active(attached)?;
    widgets::name(&toggle, &device.name)?;
    let app = app.clone();
    let machine = list.machine.clone();
    let running = list.running;
    let target = device.clone();
    toggle.on_changed(move |_| {
        // The page is rebuilt from the backend's answer, so this only sends the opposite state.
        if running {
            app.request(Request::CaptureUsb {
                id: machine.id,
                device: target.clone(),
                capture: !attached,
            });
            return;
        }
        let mut machine = machine.clone();
        machine
            .usb_devices
            .retain(|saved| usb_id(saved) != usb_id(&target));

        if !attached {
            machine.usb_devices.push(target.clone());
        }
        app.save(machine);
    });
    widgets::setting(
        Some(Glyph::Usb),
        if device.name.is_empty() {
            tr("USB devices")
        } else {
            &device.name
        },
        &detail,
        Some(OwnedWidget::new(toggle)),
    )
}
