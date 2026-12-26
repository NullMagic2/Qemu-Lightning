//! Module: lightning.manager.editor
//! Purpose: Create a machine quickly, or edit every setting of an existing one.
//! Created: 2026-12-25
//! Architecture: Forms read a copy of the machine and hand back a validated one. Sections share
//! one Stack, so moving between them keeps what was typed.
mod network;
use crate::{
    app::App,
    chooser::Pick,
    i18n::tr,
    modal::{field, Choice, Modal},
    model::{
        Firmware, Machine, Network, Request, DEFAULT_DISK_GIB, MAX_CPUS, MAX_MEMORY_MIB,
        MIN_MEMORY_MIB,
    },
    storage::StorageForm,
    widgets::{self, report, UiResult},
};
use hextk::{
    combo_box::ComboBoxText,
    entry::Entry,
    stack::Stack,
    switch::Switch,
    widget_box::WidgetBox,
    widget_object::{OwnedWidget, WidgetObject},
    SpinButton, StackSwitcher,
};
use network::Connection;
use std::{path::PathBuf, rc::Rc};

pub const FORM_GAP: i16 = 14;
const PAGE_HEIGHT: i32 = 380;
const MEMORY_STEP: f64 = 128.0;
const MAX_DISK_GIB: f64 = 65536.0;
const NAME_LENGTH: i32 = 40;
const TEXT_CHARACTERS: i32 = 60;

/// Systems offered for a new machine: identifier, title and whether it is Windows.
const SYSTEMS: [(&str, &str, bool); 5] = [
    ("win", "Windows 11", true),
    ("ubuntu", "Ubuntu", false),
    ("fedora", "Fedora", false),
    ("debian", "Debian", false),
    ("other", "Other", false),
];

fn combo(entries: &[(&str, &str)], active: &str) -> UiResult<ComboBoxText> {
    let combo = widgets::drop_down()?;

    for (id, text) in entries {
        combo.append(Some(id), tr(text))?;
    }
    combo.set_active_id(Some(active))?;
    Ok(combo)
}

fn spin(minimum: f64, maximum: f64, step: f64, value: f64) -> UiResult<SpinButton> {
    let spin = SpinButton::with_range(minimum, maximum, step)?;
    spin.set_value(value)?;
    Ok(spin)
}

/// A switch row with an explanation, added to a form section.
fn option(page: &WidgetBox, title: &str, detail: &str, active: bool) -> UiResult<Switch> {
    let toggle = Switch::new();
    toggle.set_active(active)?;
    widgets::name(&toggle, tr(title))?;
    let row = widgets::setting(
        None,
        tr(title),
        tr(detail),
        Some(OwnedWidget::new(toggle.clone())),
    )?;
    widgets::add(page, row)?;
    Ok(toggle)
}

fn text_of(entry: &Entry) -> String {
    entry.get_text().unwrap_or_default().trim().to_owned()
}

struct Basics {
    name: Entry,
    description: Entry,
    cpus: SpinButton,
    memory: SpinButton,
    firmware: ComboBoxText,
    tpm: Switch,
    kvm: Switch,
    hyperv: Switch,
}

impl Basics {
    fn build(app: &App, page: &WidgetBox, machine: &Machine) -> UiResult<Self> {
        let name = Entry::new(&machine.name)?;
        app.accept_on_enter(&name);
        widgets::add(page, field("Name", name.clone())?)?;
        let description = Entry::new(&machine.description)?;
        widgets::add(page, field("Description", description.clone())?)?;
        let cpus = spin(1.0, f64::from(MAX_CPUS), 1.0, f64::from(machine.cpus))?;
        let memory = spin(
            f64::from(MIN_MEMORY_MIB),
            f64::from(MAX_MEMORY_MIB),
            MEMORY_STEP,
            f64::from(machine.memory_mib),
        )?;
        let pair = widgets::row(FORM_GAP);
        pair.set_homogeneous(true)?;
        widgets::grow(&pair, field("CPU cores", cpus.clone())?)?;
        widgets::grow(&pair, field("Memory · MiB", memory.clone())?)?;
        widgets::add(page, pair)?;
        let firmware = combo(
            &[
                ("bios", "Legacy BIOS"),
                ("uefi", "UEFI"),
                ("windows", "Windows 11 · Secure Boot"),
            ],
            match machine.firmware {
                Firmware::Bios => "bios",
                Firmware::Uefi => "uefi",
                Firmware::WindowsSecure => "windows",
            },
        )?;
        widgets::add(page, field("Boot firmware", firmware.clone())?)?;
        let tpm = option(
            page,
            "TPM 2.0",
            "Windows 11 uses UEFI Secure Boot and TPM 2.0. TPM requires swtpm on the host.",
            machine.tpm,
        )?;
        let kvm = option(page, "Hardware CPU acceleration", "", machine.kvm)?;
        let hyperv = option(
            page,
            "Hyper-V",
            "Hyper-V enlightenments and nested virtualization for Windows & WSL2.",
            machine.kvm && machine.hyperv,
        )?;
        hyperv.widget().set_sensitive(machine.kvm)?;
        let hv_switch = hyperv.clone();
        kvm.on_changed(move |change| {
            if change.previous.active == change.current.active {
                return;
            }
            let enabled = change.current.active;
            if !enabled {
                report(hv_switch.set_active(false).map_err(Into::into));
            }
            report(
                hv_switch
                    .widget()
                    .set_sensitive(enabled)
                    .map_err(Into::into),
            );
        });
        let automatic = tpm.clone();
        firmware.connect_changed(move |combo| {
            if combo.get_active_id().ok().flatten().as_deref() == Some("windows") {
                report(automatic.set_active(true).map_err(Into::into));
            }
        });
        Ok(Self {
            name,
            description,
            cpus,
            memory,
            firmware,
            tpm,
            kvm,
            hyperv,
        })
    }

    fn apply(&self, machine: &mut Machine) -> UiResult {
        self.cpus.update()?;
        self.memory.update()?;
        machine.name = text_of(&self.name);
        machine.description = text_of(&self.description);
        machine.cpus = self.cpus.value() as u32;
        machine.memory_mib = self.memory.value() as u32;
        machine.firmware = match self.firmware.get_active_id().as_deref() {
            Some("bios") => Firmware::Bios,
            Some("windows") => Firmware::WindowsSecure,
            _ => Firmware::Uefi,
        };
        machine.tpm = self.tpm.is_active();
        machine.kvm = self.kvm.is_active();
        machine.hyperv = machine.kvm && self.hyperv.is_active();
        Ok(())
    }
}

struct Integration {
    virtio: Switch,
    single_display: Switch,
    clipboard: Switch,
    tools: Switch,
    agent: Switch,
}

impl Integration {
    fn build(page: &WidgetBox, machine: &Machine) -> UiResult<Self> {
        let form = Self {
            virtio: option(
                page,
                "VirtIO disk & network",
                "Faster storage and networking. Install the VirtIO drivers in Windows before enabling this for an existing installation. A disk-controller change can prevent booting.",
                machine.paravirtualized,
            )?,
            single_display: option(
                page,
                "One accelerated display",
                "Use Lightning alone in the local accelerated window. Requires the Lightning display driver in the guest. Turn this off for firmware setup or driver installation.",
                machine.single_lightning_display,
            )?,
            tools: option(
                page, "Guest file transfers",
                "Allow Guest Tools to start file sharing on NAT. Turning this off also stops automatic attachment of the setup CD.",
                !machine.guest_tools_disabled && (machine.file_transfers || machine.guest_packages.is_empty()),
            )?,
            clipboard: option(
                page,
                "Clipboard sharing",
                "Share copied text, images, and files between this machine and your desktop.",
                machine.clipboard_sharing,
            )?,
            agent: option(
                page,
                "QEMU Guest Agent",
                "Attach a local virtio-serial channel (org.qemu.guest_agent.0) for host-to-guest commands. Requires the VirtIO serial driver and QEMU Guest Agent service inside the guest. Applies at the next start.",
                machine.guest_agent,
            )?,
        };
        let clipboard = form.clipboard.clone();
        clipboard.widget().set_sensitive(form.tools.is_active())?;
        form.tools.on_changed(move |event| {
            if event.previous.active != event.current.active {
                report(
                    clipboard
                        .widget()
                        .set_sensitive(event.current.active)
                        .map_err(Into::into),
                );
            }
        });
        Ok(form)
    }

    fn apply(&self, machine: &mut Machine) {
        machine.paravirtualized = self.virtio.is_active();
        machine.single_lightning_display = self.single_display.is_active();
        let tools = self.tools.is_active();
        let before = !machine.guest_tools_disabled
            && (machine.file_transfers || machine.guest_packages.is_empty());
        if tools != before {
            machine.guest_tools_disabled = !tools;
            machine.file_transfers = tools;
        }
        machine.clipboard_sharing = self.clipboard.is_active();
        machine.guest_agent = self.agent.is_active();
    }
}

struct Audio {
    microphone: Switch,
    source: Entry,
}

impl Audio {
    fn build(page: &WidgetBox, machine: &Machine) -> UiResult<Self> {
        let microphone = option(
            page,
            "Microphone passthrough",
            "Share the host microphone with this VM at its next start.",
            machine.microphone_passthrough,
        )?;
        let source = Entry::new(&machine.microphone_source)?;
        source.set_placeholder_text(Some(tr("System default")))?;
        source
            .widget()
            .set_sensitive(machine.microphone_passthrough)?;
        source.widget().set_tooltip_text(Some(tr(
            "Optional PulseAudio or PipeWire source name. Leave empty for the default microphone.",
        )))?;
        widgets::add(page, field("Host input source", source.clone())?)?;
        let input = source.clone();
        microphone.on_changed(move |change| {
            report(
                input
                    .widget()
                    .set_sensitive(change.current.active)
                    .map_err(Into::into),
            );
        });
        Ok(Self { microphone, source })
    }

    fn apply(&self, machine: &mut Machine) {
        machine.microphone_passthrough = self.microphone.is_active();
        machine.microphone_source = text_of(&self.source);
    }
}

/// A row of section buttons above a Stack of scrolling pages.
struct Sections {
    column: WidgetBox,

    stack: Stack,
}

impl Sections {
    fn new() -> UiResult<Self> {
        let column = widgets::column(FORM_GAP);
        let bar = StackSwitcher::new()?;
        let stack = Stack::new();
        stack.widget().set_size_request(-1, PAGE_HEIGHT);
        bar.set_stack(Some(&stack))?;
        widgets::style(&bar, "ql-sections")?;
        widgets::add(&column, bar)?;
        widgets::grow(&column, stack.clone())?;
        Ok(Self { column, stack })
    }

    fn page(&self, title: &str) -> UiResult<WidgetBox> {
        const SCROLL_EDGE: i16 = 10;
        let page = widgets::column(FORM_GAP);
        widgets::margins(&page, [0, 0, SCROLL_EDGE, 0])?;
        let scroll = widgets::scrolled(page.clone())?;
        self.stack.add_titled(
            OwnedWidget::new(scroll),
            title.to_owned(),
            tr(title).to_owned(),
        )?;
        Ok(page)
    }
}

impl App {
    /// The full editor. The callback gets a validated machine and a new disk size, or zero.
    pub fn edit(&self, machine: &Machine, creating: bool, done: impl Fn(Machine, u64) + 'static) {
        report(self.open_editor(
            machine,
            creating.then_some(DEFAULT_DISK_GIB),
            "Basics",
            Rc::new(done),
        ));
    }

    // A settings row never opens the tabbed creation/import wizard.
    pub fn edit_basics(&self) {
        self.edit_group("Basics", |app, page, machine| {
            let form = Basics::build(app, page, machine)?;
            Ok(move |updated: &mut Machine| form.apply(updated))
        });
    }

    pub fn edit_network(&self) {
        self.edit_group("Network", |app, page, machine| {
            let form = Connection::build(app, page, machine)?;
            Ok(move |updated: &mut Machine| {
                form.apply(updated);
                Ok(())
            })
        });
    }

    pub fn edit_integration(&self) {
        self.edit_group("Guest integration", |_, page, machine| {
            let tools = option(page, "Guest file transfers", "Allow Guest Tools to start file sharing on NAT. Turning this off also stops automatic attachment of the setup CD.",
                !machine.guest_tools_disabled && (machine.file_transfers || machine.guest_packages.is_empty()))?;
            tools.widget().set_sensitive(matches!(machine.network, Network::Nat { .. }))?;
            let agent = option(page, "QEMU Guest Agent", "Attach a local virtio-serial channel (org.qemu.guest_agent.0) for host-to-guest commands. Requires the VirtIO serial driver and QEMU Guest Agent service inside the guest. Applies at the next start.", machine.guest_agent)?;
            Ok(move |updated: &mut Machine| {
                if tools.widget().is_sensitive() && tools.is_active() != (!updated.guest_tools_disabled && (updated.file_transfers || updated.guest_packages.is_empty())) {
                    updated.guest_tools_disabled = !tools.is_active();
                    updated.file_transfers = tools.is_active();
                }
                updated.guest_agent = agent.is_active();
                Ok(())
            })
        });
    }

    fn edit_group<F: Fn(&mut Machine) -> UiResult + 'static>(&self, title: &'static str,
        build: impl FnOnce(&App, &WidgetBox, &Machine) -> UiResult<F>) {
        let Some(view) = self.current() else { return };
        report((|| {
            let page = widgets::column(FORM_GAP);
            let form = build(self, &page, &view.machine)?;
            let scroll = widgets::scrolled(page)?;
            scroll.widget().set_size_request(-1, PAGE_HEIGHT);
            let app = self.clone();
            let save = Choice::primary("Save changes", move || {
                let Some(current) = app.current().filter(|v| v.machine.id == view.machine.id && v.state == "stopped") else { return false };
                let mut updated = current.machine;
                if let Err(error) = form(&mut updated) {
                    app.error(&error.to_string());
                    return false;
                }
                if let Err(error) = updated.validate() {
                    app.error(&format!("{error:#}"));
                    return false;
                }
                if matches!(&view.machine.network, Network::Nat { forwards } if !forwards.is_empty()) && !matches!(updated.network, Network::Nat { .. }) {
                    let target = app.clone();
                    let editor = app.top_layer(|l| l.serial());
                    app.confirm("Save changes", tr("Leaving NAT removes the saved port forwarding rules."), "Continue", move || {
                        target.save(updated.clone());
                        if let Some(id) = editor { target.close_modal(id); }
                    });
                    return false;
                }
                app.save(updated);
                true
            });
            self.show_modal(Modal::new(title, scroll, vec![Choice::cancel(), save]).wide())?;
            Ok(())
        })());
    }

    fn open_editor(
        &self,
        machine: &Machine,
        new_disk: Option<u64>,
        section: &str,
        done: Rc<dyn Fn(Machine, u64)>,
    ) -> UiResult {
        let creating = new_disk.is_some();
        let sections = Sections::new()?;
        let basics = Basics::build(self, &sections.page("Basics")?, machine)?;
        let storage = StorageForm::build(self, &sections.page("Storage")?, machine, new_disk)?;
        let integration = Integration::build(&sections.page("Acceleration")?, machine)?;
        let audio = Audio::build(&sections.page("Audio")?, machine)?;
        let network = Connection::build(self, &sections.page("Network")?, machine)?;
        network.link_tools(&integration.tools, &integration.clipboard)?;
        sections.stack.set_visible_child_name(section)?;
        let focus = basics.name.clone();
        let app = self.clone();
        let original = machine.clone();
        let accept = move || {
            let mut updated = original.clone();
            if let Err(error) = basics.apply(&mut updated) {
                app.error(&error.to_string());
                return false;
            }
            integration.apply(&mut updated);
            audio.apply(&mut updated);
            network.apply(&mut updated);
            let disk_gib = match storage.apply(&mut updated) {
                Ok(size) => size,
                Err(error) => {
                    app.error(&error.to_string());
                    return false;
                }
            };

            if let Err(error) = updated.validate() {
                app.error(&format!("{error:#}"));
                return false;
            }
            let mut warnings = Vec::new();
            if !creating && updated.paravirtualized != original.paravirtualized {
                warnings.push(tr("The guest must have the destination drivers installed. Keep a snapshot before changing its boot controller."));
            }
            if !creating
                && matches!(&original.network, Network::Nat { forwards } if !forwards.is_empty())
                && !matches!(&updated.network, Network::Nat { .. })
            {
                warnings.push(tr("Leaving NAT removes the saved port forwarding rules."));
            }
            if warnings.is_empty() {
                done(updated, disk_gib);
                return true;
            }
            let done = done.clone();
            let editor = app.top_layer(|layer| layer.serial());
            let target = app.clone();
            app.confirm(
                "Save changes",
                &warnings.join("\n\n"),
                "Continue",
                move || {
                    done(updated.clone(), disk_gib);
                    if let Some(serial) = editor {
                        target.close_modal(serial);
                    }
                },
            );
            false
        };
        let (title, action) = if creating {
            ("Create a virtual machine", "Create machine")
        } else {
            ("Virtual machine settings", "Save changes")
        };
        let modal = Modal::new(
            title,
            sections.column,
            vec![Choice::cancel(), Choice::primary(action, accept)],
        )
        .wide();
        self.show_modal(if section == "Basics" {
            modal.focused(focus)
        } else {
            modal
        })?;
        Ok(())
    }

    /// The short form from the design, with a way into the full editor.
    pub fn new_machine(&self) {
        report(self.open_new_machine());
    }

    fn open_new_machine(&self) -> UiResult {
        let name = Entry::new("")?;
        name.set_placeholder_text(Some(SYSTEMS[0].1))?;
        name.set_max_length(NAME_LENGTH)?;
        self.accept_on_enter(&name);
        let system = combo(&SYSTEMS.map(|(id, title, _)| (id, title)), SYSTEMS[0].0)?;
        let disk = spin(1.0, MAX_DISK_GIB, 1.0, DEFAULT_DISK_GIB as f64)?;
        let (iso_line, iso) = self.path_field("", Pick::File)?;
        let form = widgets::column(FORM_GAP);
        widgets::add(&form, field("Name", name.clone())?)?;
        widgets::add(&form, field("Operating system", system.clone())?)?;
        widgets::add(&form, field("New system disk · GiB", disk.clone())?)?;
        widgets::add(&form, field("Installation ISO", iso_line)?)?;

        let draft = Rc::new({
            let (name, disk) = (name.clone(), disk.clone());
            move || {
                let id = system.get_active_id().unwrap_or_default();
                let chosen = SYSTEMS.iter().find(|entry| entry.0 == id);
                let (_, title, windows) = chosen.copied().unwrap_or(SYSTEMS[0]);
                let typed = text_of(&name);
                let mut machine = Machine::new(if typed.is_empty() {
                    title.to_owned()
                } else {
                    typed
                });

                if windows {
                    machine.firmware = Firmware::WindowsSecure;
                    machine.tpm = true;
                }
                let medium = text_of(&iso);
                machine.iso = (!medium.is_empty()).then(|| PathBuf::from(medium));
                disk.update()?;
                UiResult::Ok((machine, disk.value() as u64))
            }
        });
        let app = self.clone();
        let quick = draft.clone();
        let create = Choice::primary("Create", move || {
            let (machine, disk_gib) = match quick() {
                Ok(values) => values,
                Err(error) => {
                    app.error(&error.to_string());
                    return false;
                }
            };

            if let Err(error) = machine.validate() {
                app.error(&format!("{error:#}"));
                return false;
            }
            app.request(Request::Create { machine, disk_gib });
            true
        });
        let app = self.clone();
        let more = Choice::plain("More options…", move || {
            let (machine, size) = match draft() {
                Ok(values) => values,
                Err(error) => {
                    app.error(&error.to_string());
                    return false;
                }
            };
            let target = app.clone();
            match app.open_editor(
                &machine,
                Some(size),
                "Basics",
                Rc::new(move |machine, disk_gib| {
                    target.request(Request::Create { machine, disk_gib });
                }),
            ) {
                Ok(()) => true,
                Err(error) => {
                    app.error(&error.to_string());
                    false
                }
            }
        });
        self.show_modal(
            Modal::new("New machine", form, vec![Choice::cancel(), more, create]).focused(name),
        )?;
        Ok(())
    }

    /// Only the storage section, for a disk conflict or the settings page.
    pub fn edit_storage(&self, machine: &Machine, done: impl Fn(Machine) + 'static) {
        report((|| {
            let page = widgets::column(FORM_GAP);
            let storage = StorageForm::build(self, &page, machine, None)?;
            let scroll = widgets::scrolled(page)?;
            scroll.widget().set_size_request(-1, PAGE_HEIGHT);
            let app = self.clone();
            let original = machine.clone();
            let save = Choice::primary("Save changes", move || {
                let mut updated = original.clone();
                if let Err(error) = storage.apply(&mut updated) {
                    app.error(&error.to_string());
                    return false;
                }

                if let Err(error) = updated.validate() {
                    app.error(&format!("{error:#}"));
                    return false;
                }
                done(updated);
                true
            });
            self.show_modal(Modal::new("Storage", scroll, vec![Choice::cancel(), save]).wide())?;
            Ok(())
        })());
    }
}

/// Explanatory text inside a form.
pub fn hint(page: &WidgetBox, text: &str) -> UiResult {
    widgets::add(
        page,
        widgets::paragraph(tr(text), "ql-dim", TEXT_CHARACTERS)?,
    )
}

/// Any control with a caption, for forms outside this module.
pub fn captioned(page: &WidgetBox, caption: &str, control: impl WidgetObject) -> UiResult {
    widgets::add(page, field(caption, control)?)
}

#[cfg(test)]
mod tests;
