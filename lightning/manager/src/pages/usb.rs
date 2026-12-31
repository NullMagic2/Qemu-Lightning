//! Module: lightning.manager.pages.usb
//! Purpose: Manage host USB storage modes and direct device passthrough for the selected VM.
//! Architecture: Two grouped translucent panels (Storage drives + Other USB devices) built
//! from native HexTk widgets (`Image`, `SlidingController`, `Switch`, `Menu`).
//! Controls are initialized before signals are connected so refreshes and rebuilds never
//! trigger spurious capture, release, or storage-mode changes.
use super::note;
use crate::{
    app::App,
    i18n::tr,
    icons::{self, Glyph, Ink},
    model::{usb_id, Request, ShareOptions, ShareProtocol, UsbDevice, UsbStorageMode},
    state::UsbList,
    usb, usb_icons,
    widgets::{self, Panel, UiResult},
};
use hextk::{
    switch::{Switch, SwitchChangeKind},
    widget_box::WidgetBox,
    widget_layout::{WidgetAlignment, WidgetLayoutAxis},
    widget_object::OwnedWidget,
    CheckMenuItem, Menu, MenuEnvironment, MenuItem, RadioMenuItem, SeparatorMenuItem, SlidingController,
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
    } else if mode == UsbStorageMode::SharedSmb && list.sharing.pending_start {
        subtitle_parts.push(tr("On next start").to_owned());
    } else if !has_host_mount && mode == UsbStorageMode::HostOnly {
        subtitle_parts.push(tr("Not mounted").to_owned());
    }
    let detail = subtitle_parts.join(" · ");

    let switcher = build_storage_switcher(
        app,
        list,
        &device,
        mode,
        live,
        is_pending,
    )?;
    widgets::center(&switcher)?;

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
        (!stacked).then(|| OwnedWidget::new(switcher.clone())),
        if stacked { "usb-summary" } else { "ql-usb-row" },
        "ql-usb-name",
    )?;
    if !stacked {
        return Ok(row);
    }
    let lines = widgets::column(6);
    widgets::add(&lines, row)?;
    widgets::align(
        &switcher,
        WidgetLayoutAxis::Horizontal,
        WidgetAlignment::Start,
    )?;
    widgets::add(&lines, switcher)?;
    widgets::panel(lines, "ql-usb-row")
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
    let windows = machine.windows_guest();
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

fn protocol_name(protocol: ShareProtocol) -> &'static str {
    match protocol {
        ShareProtocol::Automatic => tr("Automatic"),
        ShareProtocol::PrivateSmb => tr("Private SMB"),
        ShareProtocol::VirtioFs => "VirtioFS",
        ShareProtocol::NineP => "9p",
        ShareProtocol::WebDav => "WebDAV",
    }
}

fn sharing_label(protocol: ShareProtocol) -> String {
    tr("Shared ({protocol})").replace("{protocol}", protocol_name(protocol))
}

fn sharing_menu(
    env: &MenuEnvironment,
    available: &[ShareProtocol],
    options: ShareOptions,
    sharing: bool,
    guest_agent: bool,
    apply: impl Fn(ShareOptions) + 'static,
) -> UiResult<Menu> {
    use std::{cell::Cell, rc::Rc};
    let menu = Menu::new(env)?;
    let apply = Rc::new(apply);
    let draft = Rc::new(Cell::new(options));
    let mut group = Vec::new();
    let protocols = std::iter::once(ShareProtocol::Automatic).chain(available.iter().copied());
    for protocol in protocols.clone() {
        let radio = RadioMenuItem::new_with_label(group.first(), protocol_name(protocol))?;
        menu.shell().append(radio.item())?;
        if protocol == options.protocol {
            radio.check().set_active(true)?;
        }
        group.push(radio);
    }
    // HexTk activates both members on a radio change. Only dispatch the
    // selected item, including an explicit click on the initial Automatic.
    for (radio, protocol) in group.iter().zip(protocols) {
        let selected = Rc::new(Cell::new(radio.check().get_active()));
        let flag = selected.clone();
        radio
            .check()
            .connect_toggled(move |item| flag.set(item.get_active()));
        let (draft, apply) = (draft.clone(), apply.clone());
        radio.item().connect_activate(move |_| {
            if selected.get() {
                let choice = ShareOptions {
                    protocol,
                    ..draft.get()
                };
                draft.set(choice);
                apply(choice);
            }
        });
    }
    menu.shell()
        .append(&SeparatorMenuItem::new()?.menu_item())?;
    for (label, initial, read_only) in [
        (tr("Read only"), options.read_only, true),
        (tr("Auto-mount"), options.auto_mount, false),
    ] {
        if !read_only && !guest_agent {
            continue;
        }
        let check = CheckMenuItem::new_with_label(label)?;
        check.set_active(initial)?;
        let (draft, apply) = (draft.clone(), apply.clone());
        check.connect_toggled(move |item| {
            let mut choice = draft.get();
            if read_only {
                choice.read_only = item.get_active();
            } else {
                choice.auto_mount = item.get_active();
            }
            draft.set(choice);
            // Adjusting defaults must not transfer ownership of a drive.
            if sharing {
                apply(choice);
            }
        });
        menu.shell().append(check.item())?;
    }
    menu.widget().show_all()?;
    // Measure after all radios, checks and the separator are visible. Allow
    // one logical pixel per edge for fractional-scale popup rounding.
    let width = menu.measure(WidgetLayoutAxis::Horizontal, -1)?.natural;
    let height = menu.measure(WidgetLayoutAxis::Vertical, width)?.natural;
    menu.widget().set_size_request(width, height + 2);
    Ok(menu)
}

fn build_storage_switcher(
    app: &App,
    list: &UsbList,
    device: &UsbDevice,
    current: UsbStorageMode,
    live: bool,
    pending: bool,
) -> UiResult<SlidingController> {
    let machine = &list.machine;
    let machine_id = machine.id;
    let (host_label, guest_label) = mode_labels(app, machine);
    let sharing = current == UsbStorageMode::SharedSmb;
    let options = machine.usb_picker_options(device, sharing, &list.sharing.available);
    // Automatic is a user preference. Resolve its transport only in the backend.
    let shared_label = sharing_label(options.protocol);
    let env = MenuEnvironment::default();
    env.set_window_environment(&app.window().environment());
    let (strip, items) = storage_selector(&env, host_label, &shared_label, guest_label, current)?;
    widgets::name(&strip, &device.name)?;
    strip.widget().set_size_request(-1, 41);
    let [_, shared, guest] = &items;
    let owner = app.clone();
    let target = device.clone();
    let control = strip.shell().downgrade();
    let request = move |mode, share| {
        let Some(control) = control.upgrade() else {
            return;
        };
        let _ = control.widget().set_sensitive(false);
        owner.update_quiet(|state| {
            state.usb_pending.insert(usb_id(&target));
        });
        owner.request(Request::SetUsbStorageMode {
            id: machine_id,
            device: target.clone(),
            mode,
            share,
        });
    };
    if live && !list.sharing.available.is_empty() {
        let send = request.clone();
        let menu = sharing_menu(
            &env,
            &list.sharing.available,
            options,
            sharing,
            machine.guest_agent,
            move |choice| send(UsbStorageMode::SharedSmb, Some(choice)),
        )?;
        shared.set_submenu(Some(&menu))?;
    } else if !sharing {
        strip.shell().remove(shared)?;
    } else {
        shared.widget().set_sensitive(false)?;
    }
    if pending {
        strip.widget().set_sensitive(false)?;
    }
    if !live && current != UsbStorageMode::GuestOnly {
        guest.widget().set_sensitive(false)?;
    }
    connect_storage_selector(&strip, &items, current, move |mode| {
        if mode != UsbStorageMode::SharedSmb {
            request(mode, None);
        }
    });
    Ok(strip)
}

const MODES: [UsbStorageMode; 3] = [
    UsbStorageMode::HostOnly,
    UsbStorageMode::SharedSmb,
    UsbStorageMode::GuestOnly,
];

// A drive changes ownership only on explicit activation. Scrolling over
// the control must never hand a mounted device to the guest.
fn storage_selector(
    env: &MenuEnvironment,
    host: &str,
    shared: &str,
    guest: &str,
    current: UsbStorageMode,
) -> UiResult<(SlidingController, [MenuItem; 3])> {
    let strip = SlidingController::new(env);
    strip.set_wheel_selection_enabled(false);
    let host_item = strip.append(host)?;
    let shared_item = strip.append(shared)?;
    let guest_item = strip.append(guest)?;
    widgets::name(&host_item, host)?;
    widgets::name(&shared_item, shared)?;
    widgets::name(&guest_item, guest)?;
    let items = [host_item, shared_item, guest_item];
    let index = MODES.iter().position(|mode| *mode == current).unwrap_or(0);
    strip.select(&items[index])?;
    Ok((strip, items))
}

fn connect_storage_selector(
    strip: &SlidingController,
    items: &[MenuItem; 3],
    current: UsbStorageMode,
    on_select: impl Fn(UsbStorageMode) + 'static,
) {
    let ids = [items[0].id(), items[1].id(), items[2].id()];
    strip.connect_changed(move |item| {
        if let Some(index) = ids.iter().position(|id| *id == item.id()) {
            let mode = MODES[index];
            if mode != current {
                on_select(mode);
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
    fn sharing_preference_follows_the_drive_without_enabling_it() {
        use ShareProtocol::{Automatic, NineP, VirtioFs};
        let mut machine = crate::model::Machine::new("Windows".into());
        let mut drive = UsbDevice { serial: Some("abc".into()), ..Default::default() };
        let choice = ShareOptions { protocol: VirtioFs, read_only: true, auto_mount: false };
        machine.remember_usb_options(&drive, choice);
        drive.address = 42;
        assert_eq!(machine.usb_picker_options(&drive, false, &[VirtioFs]), choice);
        assert_eq!(machine.usb_picker_options(&drive, false, &[NineP]),
            ShareOptions { protocol: Automatic, ..choice });
        assert!(machine.shared_folder.is_none() && machine.usb_share.is_none());
        drive.serial = Some("different".into());
        assert_eq!(machine.usb_picker_options(&drive, false, &[VirtioFs]), ShareOptions::default());
        assert_eq!(machine.usb_picker_options(&drive, true, &[VirtioFs]).protocol, Automatic);
        assert_eq!(machine.share_options().protocol, NineP);
    }

    #[test]
    fn inactive_sharing_label_includes_the_preference() -> UiResult {
        for protocol in [ShareProtocol::Automatic, ShareProtocol::VirtioFs, ShareProtocol::PrivateSmb] {
            let label = sharing_label(protocol);
            assert!(label.contains(protocol_name(protocol)));
            let (_strip, items) = storage_selector(&MenuEnvironment::default(), "Host", &label, "Guest", UsbStorageMode::HostOnly)?;
            assert_eq!(items[1].get_label()?.as_deref(), Some(label.as_str()));
        }
        Ok(())
    }

    #[test]
    fn native_usb_menu_only_lists_available_protocols_and_dispatches_once() -> UiResult {
        use ShareProtocol::*;
        let env = MenuEnvironment::default();
        let changes = Rc::new(RefCell::new(Vec::new()));
        let log = changes.clone();
        let initial = ShareOptions { protocol: NineP, ..Default::default() };
        let menu = sharing_menu(&env, &[VirtioFs, NineP], initial, true, true,
            move |choice| log.borrow_mut().push(choice))?;
        let width = menu.widget().get_preferred_width()?.natural;
        let height = menu.widget().get_preferred_height_for_width(width)?.natural;
        menu.allocate(hextk::GdkRectangle { x: 0, y: 0, width, height }, -1)?;
        assert!(menu.scroll_arrows()?.iter().all(Option::is_none));
        let shell = menu.shell();
        let items = shell.items();
        let labels = items.iter().filter_map(|i| i.get_label().unwrap()).filter(|s| !s.is_empty()).collect::<Vec<_>>();
        assert_eq!(labels, [tr("Automatic"), "VirtioFS", "9p", tr("Read only"), tr("Auto-mount")]);
        assert!(changes.borrow().is_empty());
        shell.activate_item(&items[1], true)?;
        assert_eq!(&*changes.borrow(), &[ShareOptions { protocol: VirtioFs, ..initial }]);
        shell.activate_item(&items[4], true)?;
        shell.activate_item(&items[5], true)?;
        assert_eq!(changes.borrow().len(), 3);
        assert_eq!(changes.borrow()[2], ShareOptions { protocol: VirtioFs, read_only: true, auto_mount: false });
        menu.widget().destroy();
        Ok(())
    }

    #[test]
    fn usb_menu_open_and_draft_do_not_capture_a_drive() -> UiResult {
        let env = MenuEnvironment::default();
        let changes = Rc::new(RefCell::new(Vec::new()));
        let log = changes.clone();
        let (strip, items) = storage_selector(&env, "Host", "Shared", "Guest", UsbStorageMode::HostOnly)?;
        let menu = sharing_menu(&env, &[ShareProtocol::VirtioFs], Default::default(), false, false,
            move |choice| log.borrow_mut().push(choice))?;
        items[1].set_submenu(Some(&menu))?;
        strip.widget().show_all()?;
        strip.shell().activate_item(&items[1], false)?;
        assert_eq!(strip.selected().unwrap().id(),items[0].id());
        let shell = menu.shell();
        let choices = shell.items();
        assert_eq!(choices.len(), 4);
        shell.activate_item(&choices[3], true)?;
        assert!(changes.borrow().is_empty());
        shell.activate_item(&choices[0], true)?;
        assert_eq!(&*changes.borrow(), &[ShareOptions { read_only: true, ..Default::default() }]);
        strip.widget().destroy();
        Ok(())
    }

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
    fn storage_selector_only_requests_newly_activated_mode_and_disables_wheel() -> UiResult {
        for current in MODES {
            let changes = Rc::new(RefCell::new(Vec::new()));
            let env = MenuEnvironment::default();
            let (strip, items) =
                storage_selector(&env, "Ubuntu only", "Shared (Private SMB)", "Windows only", current)?;
            assert!(!strip.wheel_selection_enabled());
            let log = changes.clone();
            connect_storage_selector(&strip, &items, current, move |mode| log.borrow_mut().push(mode));
            let selected = items
                .iter()
                .position(|it| Some(it.id()) == strip.selected().map(|s| s.id()))
                .unwrap();
            assert_eq!(MODES[selected], current);
            strip.select(&items[selected])?;
            assert!(changes.borrow().is_empty());
            let next = (selected + 1) % items.len();
            strip.select(&items[next])?;
            strip.widget().destroy();
            assert_eq!(&*changes.borrow(), &[MODES[next]]);
        }
        Ok(())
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
            sharing: Default::default(),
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
