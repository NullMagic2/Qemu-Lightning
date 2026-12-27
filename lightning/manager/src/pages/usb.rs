//! Module: lightning.manager.pages.usb
//! Purpose: Manage host USB storage modes and direct device passthrough for the selected VM.
//! Architecture: Two grouped translucent panels (Storage drives + Other USB devices) built
//! from native HexTk widgets (`Image`, `StackSwitcher`, `Stack`, `Switch`, `Popover` menu).
//! Controls are initialized before signals are connected so refreshes and rebuilds never
//! trigger spurious capture, release, or storage-mode changes.
use super::note;
use crate::{
    app::App,
    i18n::tr,
    icons::{self, Glyph, Ink},
    menu::{self, Item, Mark},
    model::{usb_id, Request, UsbDevice, UsbStorageMode},
    state::UsbList,
    usb, usb_icons,
    widgets::{self, report, Panel, UiResult},
};
use hextk::{
    stack::{Stack, StackChangeKind},
    stack_switcher::StackSwitcher,
    switch::{Switch, SwitchChangeKind},
    widget_box::WidgetBox,
    widget_layout::{WidgetAlignment, WidgetLayoutAxis},
    widget_object::OwnedWidget,
};
use std::collections::HashSet;

mod picker;

const ICON_COL_WIDTH: i32 = 56;
const ICON_SIZE: u32 = 52;
const PAIRED_KEYBOARD_SIZE: u32 = 38;
const PAIRED_MOUSE_SIZE: u32 = 18;
const KEYBOARD_ICON: &str = "icons/065-slim-keyboard.png";
const MOUSE_ICON: &str = "icons/061-optical-mouse.png";

#[derive(Clone, Debug, PartialEq)]
struct Partitioned {
    storage: Vec<(UsbDevice, bool)>,
    other: Vec<(UsbDevice, bool, bool)>,
    paired_reserved_input: bool,
}

/// Partition live and saved USB devices into storage drives, other devices,
/// and whether unattached reserved keyboard+mouse inputs should be paired visually.
fn partition_devices(list: &UsbList) -> Partitioned {
    let mut devices: Vec<(UsbDevice, bool)> =
        list.devices.iter().cloned().map(|d| (d, true)).collect();

    for saved in &list.machine.usb_devices {
        let already_present = devices
            .iter()
            .any(|(d, _)| usb::same_device(d, saved) || usb_id(d) == usb_id(saved));
        if !already_present {
            devices.push((saved.clone(), false));
        }
    }

    let mut storage = Vec::new();
    let mut other_raw = Vec::new();
    let mut reserved_keyboards = Vec::new();
    let mut reserved_mice = Vec::new();

    for (device, live) in devices {
        let attached = list
            .machine
            .usb_devices
            .iter()
            .any(|saved| usb::same_device(saved, &device) || usb_id(saved) == usb_id(&device));
        let reserved = list.reserved.contains(&usb_id(&device));

        if device.is_storage && !reserved {
            storage.push((device, live));
        } else if reserved && !attached && device.device_kind == "keyboard" {
            reserved_keyboards.push((device, live));
        } else if reserved && !attached && device.device_kind == "mouse" {
            reserved_mice.push((device, live));
        } else {
            other_raw.push((device, live, reserved));
        }
    }

    let paired_reserved_input = !reserved_keyboards.is_empty() && !reserved_mice.is_empty();
    if !paired_reserved_input {
        for (d, live) in reserved_keyboards.into_iter().chain(reserved_mice) {
            other_raw.push((d, live, true));
        }
    }

    Partitioned {
        storage,
        other: other_raw,
        paired_reserved_input,
    }
}

pub fn fill(app: &App, page: &WidgetBox) -> UiResult {
    header(app, page)?;

    let (list, pending) = app.read(|state| (state.usb.clone(), state.usb_pending.clone()));
    let Some(list) = list else {
        if let Some(view) = app.current() {
            app.request(Request::UsbDevices(view.machine.id));
        }
        return note(page, "Loading devices…");
    };

    let partitioned = partition_devices(&list);
    if partitioned.storage.is_empty()
        && partitioned.other.is_empty()
        && !partitioned.paired_reserved_input
    {
        return note(page, "No USB devices found.");
    }

    if !partitioned.storage.is_empty() {
        section_heading(page, "Storage drives")?;
        let mut rows = Vec::with_capacity(partitioned.storage.len());
        for (device, live) in partitioned.storage {
            rows.push(storage_row(app, &list, &pending, device, live)?);
        }
        group_panel(page, rows)?;
        storage_info_line(page, mode_labels(app, &list.machine).1)?;
    }

    if !partitioned.other.is_empty() || partitioned.paired_reserved_input {
        section_heading(page, "Other USB devices")?;
        let mut rows = Vec::with_capacity(
            partitioned.other.len() + usize::from(partitioned.paired_reserved_input),
        );
        for (device, live, reserved) in partitioned.other {
            rows.push(other_row(app, &list, &pending, device, live, reserved)?);
        }
        if partitioned.paired_reserved_input {
            rows.push(paired_reserved_row(app, &list)?);
        }
        group_panel(page, rows)?;
    }

    Ok(())
}

fn header(app: &App, page: &WidgetBox) -> UiResult {
    let line = widgets::row(12);
    let title = widgets::label(tr("USB devices"), "ql-h2")?;
    widgets::center(&title)?;
    widgets::grow(&line, title)?;

    if layout(app) == Layout::Inline {
        let hint = widgets::label(tr("Click a device icon to change it."), "ql-usb-info")?;
        widgets::center(&hint)?;
        widgets::add(&line, hint)?;
    }
    let refresh = widgets::icon_button(
        Glyph::Restart,
        18,
        Ink::Normal,
        tr("Refresh USB devices"),
        "ql-round",
    )?;
    let app_clone = app.clone();
    refresh.connect_clicked(move |_| {
        if let Some(view) = app_clone.current() {
            app_clone.request(Request::UsbDevices(view.machine.id));
        }
    })?;
    widgets::add_end(&line, refresh)?;
    widgets::margins(&line, [0, 0, 0, 10])?;
    widgets::add(page, line)
}

fn section_heading(page: &WidgetBox, text: &str) -> UiResult {
    let label = widgets::label(tr(text), "ql-usb-heading")?;
    widgets::margins(&label, [0, 8, 0, 8])?;
    widgets::add(page, label)
}

fn group_panel(page: &WidgetBox, mut rows: Vec<Panel>) -> UiResult {
    if let Some(last) = rows.last_mut() {
        widgets::style(last, "last")?;
    }
    let body = widgets::column(0);
    for row in rows {
        widgets::add(&body, row)?;
    }
    let group = widgets::panel(body, "ql-usb-group")?;
    widgets::margins(&group, [0, 0, 0, 10])?;
    widgets::add(page, group)
}

fn storage_info_line(page: &WidgetBox, guest: &str) -> UiResult {
    let line = widgets::row(8);
    let icon = icons::glyph(Glyph::Info, 16, Ink::Dim)?;
    widgets::center(&icon)?;
    widgets::add(&line, icon)?;
    let text = widgets::paragraph(
        &tr("Selecting “{guest}” safely unmounts the drive from the host first.")
            .replace("{guest}", guest),
        "ql-usb-info",
        96,
    )?;
    widgets::center(&text)?;
    widgets::grow(&line, text)?;
    widgets::margins(&line, [2, 0, 0, 10])?;
    widgets::add(page, line)
}

fn leading_device_icon(app: &App, device: &UsbDevice) -> UiResult<OwnedWidget> {
    let resolved = usb::resolve_icon(device);
    let button = picker::button(app, device, resolved.path, resolved.fallback_key, ICON_SIZE)?;
    button
        .widget()
        .set_size_request(ICON_COL_WIDTH, ICON_SIZE as i32);
    Ok(OwnedWidget::new(button))
}

fn storage_row(
    app: &App,
    list: &UsbList,
    pending: &HashSet<String>,
    device: UsbDevice,
    live: bool,
) -> UiResult<Panel> {
    let key = usb_id(&device);
    let is_pending = pending.contains(&key);
    let mode = usb::storage_mode_for(&list.machine, &device);
    let has_host_mount = device
        .mount_points
        .iter()
        .any(|mp| !usb::is_protected_mount(mp));

    let mut subtitle_parts = Vec::new();
    if let Some(bytes) = device.capacity_bytes {
        subtitle_parts.push(usb::format_capacity(bytes));
    }
    if is_pending {
        subtitle_parts.push(tr("Updating…").to_owned());
    } else if !live {
        subtitle_parts.push(tr("Disconnected (saved)").to_owned());
    } else if !has_host_mount && mode == UsbStorageMode::HostOnly {
        subtitle_parts.push(tr("Not mounted").to_owned());
    }
    let detail = subtitle_parts.join(" · ");

    let (switcher, _stack, shared_id) = build_storage_switcher(
        app,
        &list.machine,
        &device,
        mode,
        live,
        has_host_mount,
        is_pending,
    )?;
    let control_row = widgets::panel(switcher.clone(), "ql-tabs")?;
    widgets::center(&control_row)?;
    if mode == UsbStorageMode::SharedSmb {
        if let Some(shared) = switcher.button(shared_id) {
            let content = widgets::row(8);
            widgets::align(
                &content,
                WidgetLayoutAxis::Horizontal,
                WidgetAlignment::Center,
            )?;
            let title = tr("Shared (Private SMB)");
            let label = widgets::label(title, "usb-shared")?;
            widgets::name(&shared, title)?;
            widgets::center(&label)?;
            widgets::add(&content, label)?;
            let arrow = icons::glyph(Glyph::Down, 16, Ink::Accent)?;
            widgets::center(&arrow)?;
            widgets::add(&content, arrow)?;
            shared
                .button()
                .set_child(Some(&OwnedWidget::new(content)))?;
            shared
                .widget()
                .set_tooltip_text(Some(tr("Sharing details")))?;
            let anchor = shared.button().downgrade();
            let owner = app.clone();
            let path = list
                .machine
                .shared_folder
                .as_ref()
                .or_else(|| device.mount_points.first())
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| tr("Private share").to_owned());
            shared.connect_clicked(move |_| {
                let folder = path.clone();
                let app = owner.clone();
                let item = Item::new(
                    Mark::Icon(Glyph::Folder),
                    tr("Shared folder (9p)"),
                    move || {
                        app.notice(tr("Shared folder (9p)"), &folder);
                    },
                )
                .checked(true);
                if let Some(anchor) = anchor.upgrade() {
                    report(menu::open(&anchor.widget(), owner.context(), vec![item]));
                }
            })?;
        }
    }

    let title = if device.name.is_empty() {
        tr("Storage drives")
    } else {
        &device.name
    };

    let stacked = layout(app) != Layout::Inline;
    let row = widgets::setting_with_leading(
        Some(leading_device_icon(app, &device)?),
        title,
        &detail,
        (!stacked).then(|| OwnedWidget::new(control_row.clone())),
        if stacked { "usb-summary" } else { "ql-usb-row" },
        "ql-usb-name",
    )?;
    if !stacked {
        return Ok(row);
    }
    let lines = widgets::column(6);
    widgets::add(&lines, row)?;
    widgets::align(
        &control_row,
        WidgetLayoutAxis::Horizontal,
        WidgetAlignment::Start,
    )?;
    widgets::add(&lines, control_row)?;
    widgets::panel(lines, "ql-usb-row")
}

fn mode_page_name(mode: UsbStorageMode) -> &'static str {
    match mode {
        UsbStorageMode::HostOnly => "host",
        UsbStorageMode::SharedSmb => "shared",
        UsbStorageMode::GuestOnly => "guest",
    }
}

fn mode_from_page_name(name: &str) -> Option<UsbStorageMode> {
    match name {
        "host" => Some(UsbStorageMode::HostOnly),
        "shared" => Some(UsbStorageMode::SharedSmb),
        "guest" => Some(UsbStorageMode::GuestOnly),
        _ => None,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Layout {
    Inline,
    Stacked,
    Compact,
}

pub(crate) fn layout(app: &App) -> Layout {
    let width = app.window().widget().allocation().width;
    let sidebar = app
        .sidebar_width()
        .unwrap_or(if width < 850 { 205 } else { 280 });
    match width - sidebar {
        800.. => Layout::Inline,
        640.. => Layout::Stacked,
        _ => Layout::Compact,
    }
}

fn mode_labels(app: &App, machine: &crate::model::Machine) -> (&'static str, &'static str) {
    if layout(app) == Layout::Compact {
        return (tr("Host"), tr("Guest"));
    }
    static UBUNTU: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let ubuntu = !app.read(|s| s.remote)
        && *UBUNTU.get_or_init(|| {
            std::fs::read_to_string("/etc/os-release")
                .unwrap_or_default()
                .lines()
                .any(|line| {
                    line.strip_prefix("ID=")
                        .is_some_and(|id| id.trim_matches('"') == "ubuntu")
                })
        });
    let name = machine.name.to_lowercase();
    let windows = ["windows", "win10", "win11"]
        .iter()
        .any(|part| name.contains(part))
        || machine.firmware == crate::model::Firmware::WindowsSecure;
    (
        if ubuntu {
            tr("Ubuntu only")
        } else {
            tr("Host only")
        },
        if windows {
            tr("Windows only")
        } else {
            tr("Guest only")
        },
    )
}

fn build_storage_switcher(
    app: &App,
    machine: &crate::model::Machine,
    device: &UsbDevice,
    current: UsbStorageMode,
    live: bool,
    has_host_mount: bool,
    pending: bool,
) -> UiResult<(StackSwitcher, Stack, hextk::stack::StackChildId)> {
    let stack = Stack::new();
    let machine_id = machine.id;
    let (host, guest) = mode_labels(app, machine);

    let add_page = |name: &str, title: String| -> UiResult<hextk::stack::StackChildId> {
        let placeholder = widgets::row(0);
        placeholder.widget().show()?;
        Ok(stack.add_titled(OwnedWidget::new(placeholder), name.to_owned(), title)?)
    };

    let host_id = add_page("host", host.to_owned())?;
    let shared_id = add_page("shared", tr("Shared").to_owned())?;
    let guest_id = add_page("guest", guest.to_owned())?;

    // Initialize selection BEFORE attaching any callback so rebuilds never fire requests.
    stack.set_visible_child_name(mode_page_name(current))?;

    let switcher = StackSwitcher::new()?;
    switcher.set_stack(Some(&stack))?;
    widgets::style(&switcher, "ql-sections ql-usb-mode")?;
    switcher.refresh()?;
    let compact = layout(app) == Layout::Compact;
    let shared_width = match crate::i18n::current() {
        crate::i18n::Language::En => 216,
        crate::i18n::Language::El => 272,
        _ => 254,
    };
    let shared_width = if compact {
        widgets::style(&switcher, "usb-compact")?;
        shared_width - 42
    } else {
        shared_width
    };
    for (id, width) in [
        (host_id, if compact { 56 } else { 123 }),
        (shared_id, shared_width),
        (guest_id, if compact { 56 } else { 131 }),
    ] {
        if let Some(button) = switcher.button(id) {
            button.widget().set_size_request(width, -1);
        }
    }
    widgets::name(&switcher, &device.name)?;

    if pending {
        switcher.widget().set_sensitive(false)?;
    } else {
        if !live && current != UsbStorageMode::GuestOnly {
            if let Some(btn) = switcher.button(guest_id) {
                btn.widget().set_sensitive(false)?;
            }
        }
        if !has_host_mount && current != UsbStorageMode::SharedSmb {
            if let Some(btn) = switcher.button(shared_id) {
                btn.widget().set_sensitive(false)?;
                btn.widget()
                    .set_tooltip_text(Some(tr("Mount the drive on the host to enable sharing.")))?;
            }
        }
    }

    let app_clone = app.clone();
    let target = device.clone();
    connect_storage_stack(&stack, current, move |next_mode| {
        let key = usb_id(&target);
        app_clone.update(|state| {
            state.usb_pending.insert(key.clone());
        });
        app_clone.request(Request::SetUsbStorageMode {
            id: machine_id,
            device: target.clone(),
            mode: next_mode,
        });
    });

    Ok((switcher, stack, shared_id))
}

fn connect_storage_stack(
    stack: &Stack,
    current: UsbStorageMode,
    on_select: impl Fn(UsbStorageMode) + 'static,
) {
    let weak = stack.downgrade();
    stack.connect_changed(move |kind| {
        if *kind != StackChangeKind::Selection {
            return;
        }
        let Some(stack) = weak.upgrade() else {
            return;
        };
        let Some(name) = stack.visible_child_name() else {
            return;
        };
        if let Some(next) = mode_from_page_name(&name) {
            if next != current {
                on_select(next);
            }
        }
    });
}

fn other_row(
    app: &App,
    list: &UsbList,
    pending: &HashSet<String>,
    device: UsbDevice,
    live: bool,
    reserved: bool,
) -> UiResult<Panel> {
    let key = usb_id(&device);
    let is_pending = pending.contains(&key);
    let attached = list
        .machine
        .usb_devices
        .iter()
        .any(|saved| usb::same_device(saved, &device) || usb_id(saved) == key);

    let mut detail_parts = Vec::new();
    if reserved {
        detail_parts.push(tr("Reserved for host").to_owned());
    }
    if is_pending {
        detail_parts.push(tr("Updating…").to_owned());
    } else if !live {
        detail_parts.push(tr("Disconnected (saved)").to_owned());
    }
    let detail = detail_parts.join(" · ");

    let control = if reserved && !attached {
        let lock = icons::glyph(Glyph::Lock, 18, Ink::Dim)?;
        widgets::center(&lock)?;
        Some(OwnedWidget::new(lock))
    } else {
        // Allow a saved keyboard or pointer to be deselected on older profiles.
        let toggle = Switch::new();
        toggle.set_active(attached)?;
        if is_pending {
            toggle.widget().set_sensitive(false)?;
        }
        widgets::name(&toggle, &device.name)?;
        let app_clone = app.clone();
        let id = list.machine.id;
        let target = device.clone();
        connect_toggle(&toggle, move |capture| {
            let pending_key = usb_id(&target);
            app_clone.update(|state| {
                state.usb_pending.insert(pending_key.clone());
            });
            app_clone.request(Request::CaptureUsb {
                id,
                device: target.clone(),
                capture,
            });
        });
        Some(OwnedWidget::new(toggle))
    };

    let title = if device.name.is_empty() {
        tr("USB devices")
    } else {
        &device.name
    };

    widgets::setting_with_leading(
        Some(leading_device_icon(app, &device)?),
        title,
        &detail,
        control,
        "ql-usb-row",
        "ql-usb-name",
    )
}

fn paired_reserved_row(app: &App, list: &UsbList) -> UiResult<Panel> {
    let pair = widgets::row(0);
    pair.widget()
        .set_size_request(ICON_COL_WIDTH, ICON_SIZE as i32);
    widgets::align(&pair, WidgetLayoutAxis::Horizontal, WidgetAlignment::Center)?;
    widgets::center(&pair)?;

    for (kind, path, size) in [
        ("keyboard", KEYBOARD_ICON, PAIRED_KEYBOARD_SIZE),
        ("mouse", MOUSE_ICON, PAIRED_MOUSE_SIZE),
    ] {
        if let Some(device) = list.devices.iter().find(|d| {
            d.device_kind == kind
                && list.reserved.contains(&usb_id(d))
                && !list
                    .machine
                    .usb_devices
                    .iter()
                    .any(|saved| usb::same_device(saved, d) || usb_id(saved) == usb_id(d))
        }) {
            widgets::add(&pair, picker::button(app, device, path, kind, size)?)?;
        } else {
            let image = usb_icons::device_image(path, kind, size, size)?;
            widgets::center(&image)?;
            widgets::add(&pair, image)?;
        }
    }

    let lock = icons::glyph(Glyph::Lock, 18, Ink::Dim)?;
    widgets::center(&lock)?;

    widgets::setting_with_leading(
        Some(OwnedWidget::new(pair)),
        tr("Keyboard and mouse"),
        tr("Reserved for host"),
        Some(OwnedWidget::new(lock)),
        "ql-usb-row",
        "ql-usb-name",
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
    use crate::model::Machine;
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

    #[test]
    fn rebuilding_storage_stack_does_not_emit_spurious_mode_change() {
        let changes = Rc::new(RefCell::new(Vec::new()));
        for changed in [false, true] {
            let stack = Stack::new();
            for (name, title) in [
                ("host", "Host only"),
                ("shared", "Shared"),
                ("guest", "Guest only"),
            ] {
                let p = widgets::row(0);
                p.widget().show().unwrap();
                stack
                    .add_titled(OwnedWidget::new(p), name.into(), title.into())
                    .unwrap();
            }
            stack.set_visible_child_name("shared").unwrap();

            let log = changes.clone();
            connect_storage_stack(&stack, UsbStorageMode::SharedSmb, move |m| {
                log.borrow_mut().push(m);
            });
            if changed {
                stack.set_visible_child_name("guest").unwrap();
            }
            stack.widget().destroy();
            assert_eq!(changes.borrow().len(), usize::from(changed));
        }
        assert_eq!(&*changes.borrow(), &[UsbStorageMode::GuestOnly]);
    }

    #[test]
    fn partitions_storage_other_paired_reserved_and_missing_saved_devices() {
        let mut machine = Machine::new("Test VM".into());
        let missing_saved = UsbDevice {
            vendor: 0x045e,
            product: 0x0b12,
            bus: 1,
            address: 9,
            name: "Xbox Wireless Controller".into(),
            device_kind: "controller".into(),
            ..Default::default()
        };
        let saved_reserved_kbd = UsbDevice {
            vendor: 0x046d,
            product: 0xc31c,
            bus: 1,
            address: 10,
            name: "Saved Keyboard".into(),
            device_kind: "keyboard".into(),
            ..Default::default()
        };
        machine.usb_devices.push(missing_saved.clone());
        machine.usb_devices.push(saved_reserved_kbd.clone());

        let drive = UsbDevice {
            vendor: 0x0781,
            product: 0x5581,
            bus: 2,
            address: 3,
            name: "SanDisk Ultra".into(),
            is_storage: true,
            device_kind: "flash-drive".into(),
            capacity_bytes: Some(64_000_000_000),
            ..Default::default()
        };
        let kbd = UsbDevice {
            vendor: 0x046d,
            product: 0x0001,
            bus: 1,
            address: 2,
            name: "USB Keyboard".into(),
            device_kind: "keyboard".into(),
            ..Default::default()
        };
        let mouse = UsbDevice {
            vendor: 0x046d,
            product: 0x0002,
            bus: 1,
            address: 3,
            name: "USB Mouse".into(),
            device_kind: "mouse".into(),
            ..Default::default()
        };

        let list = UsbList {
            machine,
            devices: vec![
                drive.clone(),
                kbd.clone(),
                mouse.clone(),
                saved_reserved_kbd.clone(),
            ],
            reserved: vec![usb_id(&kbd), usb_id(&mouse), usb_id(&saved_reserved_kbd)],
        };

        let parts = partition_devices(&list);
        assert_eq!(parts.storage.len(), 1);
        assert_eq!(parts.storage[0].0.name, "SanDisk Ultra");
        assert!(parts.paired_reserved_input);
        // Saved reserved keyboard + missing saved controller must remain in `other`
        assert_eq!(parts.other.len(), 2);
        assert!(parts
            .other
            .iter()
            .any(|(d, live, res)| d.name == "Saved Keyboard" && *live && *res));
        assert!(parts
            .other
            .iter()
            .any(|(d, live, _)| d.name == "Xbox Wireless Controller" && !*live));
    }
}
