//! Module: lightning.manager.storage
//! Purpose: List, add, edit and detach the storage devices of one machine.
//! Created: 2026-10-08
//! Architecture: The form owns an Attachments draft and redraws its list after each change. Only
//! the caller stores the result, so Cancel leaves the machine as it was.
use crate::{
    app::App,
    attachments::{Attachments, Device, Kind},
    chooser::Pick,
    editor::{captioned, hint, FORM_GAP},
    i18n::tr,
    icons::{Glyph, Ink},
    menu::{self, Item, Mark},
    modal::{Choice, Modal},
    model::{validate_path, Machine},
    widgets::{self, report, Panel, UiResult},
};
use hextk::{
    check_button::CheckButton, entry::Entry, widget_box::WidgetBox, widget_object::OwnedWidget,
    SpinButton,
};
use std::{cell::RefCell, path::PathBuf, rc::Rc};

const MAX_DISK_GIB: f64 = 65536.0;
const BUTTON_GAP: i16 = 8;
const TRASH_ICON: u32 = 16;

/// The new system disk offered while a machine is being created.
struct SystemDisk {
    create: CheckButton,
    size: SpinButton,
}

pub struct StorageForm {
    list: Rc<DeviceList>,
    shared: Entry,
    system: Option<SystemDisk>,
}

struct DeviceList {
    app: App,
    rows: WidgetBox,
    draft: RefCell<Attachments>,
}

impl StorageForm {
    pub fn build(
        app: &App,
        page: &WidgetBox,
        machine: &Machine,
        disk_gib: Option<u64>,
    ) -> UiResult<Self> {
        let list = Rc::new(DeviceList {
            app: app.clone(),
            rows: widgets::column(0),
            draft: RefCell::new(Attachments::of(machine)),
        });
        widgets::add(page, list.rows.clone())?;
        list.refresh()?;
        widgets::add(page, list.clone().add_button()?)?;
        hint(page, "Remove detaches the device. Image files are kept.")?;
        let system = if let Some(size) = disk_gib {
            Some(system_disk(page, machine, size)?)
        } else {
            None
        };
        let folder = machine
            .shared_folder
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (line, shared) = app.path_field(&folder, Pick::Folder)?;
        captioned(page, "Shared folder · read/write", line)?;
        hint(page, "Shared folders use 9p and need guest support.")?;
        Ok(Self {
            list,
            shared,
            system,
        })
    }

    /// Store the draft and return the size of a disk to create, or zero.
    pub fn apply(&self, machine: &mut Machine) -> UiResult<u64> {
        let draft = self.list.draft.borrow();
        draft.apply(machine);
        let folder = self.shared.get_text().unwrap_or_default();
        let folder = folder.trim();
        let folder = (!folder.is_empty()).then(|| PathBuf::from(folder));
        if machine.shared_folder != folder {
            machine.shared_usb = None;
            machine.usb_share = None;
            machine.shared_folder = folder;
        }
        if let Some(system) = self
            .system
            .as_ref()
            .filter(|s| s.create.is_active() && !draft.has_disk())
        {
            system.size.update()?;
            Ok(system.size.value() as u64)
        } else {
            Ok(0)
        }
    }
}

fn system_disk(page: &WidgetBox, machine: &Machine, disk_gib: u64) -> UiResult<SystemDisk> {
    let create = CheckButton::new(tr("Create a system disk when no disk is attached"));
    create.set_active(machine.disks.is_empty())?;
    let size = SpinButton::with_range(1.0, MAX_DISK_GIB, 1.0)?;
    size.set_value(disk_gib as f64)?;
    size.widget().set_sensitive(create.is_active())?;
    let control = size.clone();
    create.connect_toggled(move |change| {
        report(
            control
                .widget()
                .set_sensitive(change.current)
                .map_err(Into::into),
        );
    })?;
    widgets::add(page, create.clone())?;
    captioned(page, "New system disk · GiB", size.clone())?;
    Ok(SystemDisk { create, size })
}

impl DeviceList {
    /// Rebuild later, because the button that asked for it is one of the rows.
    fn refresh_later(self: &Rc<Self>) {
        let list = self.clone();
        self.app.context().post(move || report(list.refresh()));
    }

    fn refresh(self: &Rc<Self>) -> UiResult {
        widgets::clear(&self.rows)?;
        let devices = self.draft.borrow().0.clone();

        if devices.is_empty() {
            hint(&self.rows, "No devices attached")?;
        }
        for (index, device) in devices.iter().enumerate() {
            widgets::add(&self.rows, self.row(index, device)?)?;
        }
        OwnedWidget::new(self.rows.clone()).show_all()?;
        Ok(())
    }

    fn row(self: &Rc<Self>, index: usize, device: &Device) -> UiResult<Panel> {
        let buttons = widgets::row(BUTTON_GAP);
        let edit = widgets::button(None, tr("Edit"), "ql-neutral ql-small")?;
        let remove = widgets::icon_button(
            Glyph::Trash,
            TRASH_ICON,
            Ink::Normal,
            tr("Remove"),
            "ql-round",
        )?;
        let list = self.clone();
        let kept = device.clone();
        edit.connect_clicked(move |_| {
            let target = list.clone();
            report(device_dialog(&list.app, &kept, move |device| {
                if let Some(slot) = target.draft.borrow_mut().0.get_mut(index) {
                    *slot = device;
                }
                target.refresh_later();
            }));
        })?;
        let list = self.clone();
        remove.connect_clicked(move |_| {
            let mut draft = list.draft.borrow_mut();

            if index < draft.0.len() {
                draft.0.remove(index);
            }
            drop(draft);
            list.refresh_later();
        })?;
        widgets::add(&buttons, edit)?;
        widgets::add(&buttons, remove)?;
        let name = device.disk.path.file_name().unwrap_or_default();
        let detail = format!(
            "{} · {} · {}",
            device.kind.short(),
            device.disk.format.to_uppercase(),
            device.disk.path.display()
        );
        widgets::setting(
            Some(Glyph::Disk),
            &name.to_string_lossy(),
            &detail,
            Some(OwnedWidget::new(buttons)),
        )
    }

    fn add_button(self: Rc<Self>) -> UiResult<WidgetBox> {
        let line = widgets::row(BUTTON_GAP);
        let button = widgets::button(Some(Glyph::Plus), tr("Add"), "ql-neutral ql-small")?;
        let anchor = button.widget().clone();
        let context = self.app.context().clone();
        button.connect_clicked(move |_| {
            let items = Kind::ALL
                .into_iter()
                .map(|kind| {
                    let list = self.clone();
                    Item::new(Mark::Icon(Glyph::Disk), tr(kind.add_title()), move || {
                        list.add(kind)
                    })
                })
                .collect();
            report(menu::open(&anchor, &context, items));
        })?;
        widgets::add(&line, button)?;
        Ok(line)
    }

    fn add(self: &Rc<Self>, kind: Kind) {
        if let Some(limit) = self.draft.borrow().full(kind) {
            let text = tr("Maximum number of devices:");
            self.app.error(&format!("{text} {limit}"));
            return;
        }
        let blank = Device {
            kind,
            disk: kind.blank(),
        };
        let list = self.clone();
        report(device_dialog(&self.app, &blank, move |device| {
            list.draft.borrow_mut().0.push(device);
            list.refresh_later();
        }));
    }
}

fn device_dialog(app: &App, device: &Device, done: impl Fn(Device) + 'static) -> UiResult {
    let form = widgets::column(FORM_GAP);
    let (line, path) = app.path_field(&device.disk.path.to_string_lossy(), Pick::File)?;
    app.accept_on_enter(&path);
    captioned(&form, "Image file", line)?;
    let format = widgets::drop_down()?;
    format.append(Some("qcow2"), "QCOW2")?;
    format.append(Some("raw"), tr("Raw"))?;
    format.set_active_id(Some(&device.disk.format))?;
    let read_only = CheckButton::new(tr("Read only"));
    read_only.set_active(device.disk.read_only)?;

    if device.kind != Kind::Optical {
        captioned(&form, "Image format", format.clone())?;
        widgets::add(&form, read_only.clone())?;
    }
    let target = app.clone();
    let original = device.clone();
    let field = path.clone();
    let apply = Choice::primary("Apply", move || {
        let mut device = original.clone();
        device.disk.path = PathBuf::from(field.get_text().unwrap_or_default().trim());
        device.disk.read_only = read_only.is_active();

        if let Some(id) = format.get_active_id() {
            device.disk.format = id;
        }
        if let Err(error) = validate_path(&device.disk.path) {
            target.error(&error.to_string());
            return false;
        }
        done(device);
        true
    });
    app.show_modal(
        Modal::new("Storage device", form, vec![Choice::cancel(), apply]).focused(path),
    )?;
    Ok(())
}
