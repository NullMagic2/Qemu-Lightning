//! Module: lightning.manager.pages.settings
//! Purpose: Change processor, memory and storage, and reach every other machine tool.
//! Created: 2026-12-25
//! Architecture: Common settings save at once. Complex edits open only their own form.
use super::{heading, note, rows};
use crate::{
    app::App,
    i18n::tr,
    icons::Glyph,
    model::{HardwareChange, Machine, Network, Request, MAX_CPUS, MIB_PER_GIB},
    widgets::{self, report, Panel, UiResult},
};
use hextk::{
    switch::{Switch, SwitchChangeKind},
    widget_box::WidgetBox,
    widget_object::OwnedWidget,
};

const CPUS: [u32; 8] = [1, 2, 4, 6, 8, 12, 16, 24];
const MEMORY_GIB: [u32; 9] = [2, 4, 6, 8, 12, 16, 24, 32, 64];
const SECTION_GAP: i16 = 22;

pub fn fill(app: &App, page: &WidgetBox) -> UiResult {
    let Some(view) = app.current() else {
        return Ok(());
    };
    let machine = view.machine;
    let stopped = view.state == "stopped";
    heading(page, "Settings")?;
    note(
        page,
        if stopped {
            "Changes apply the next time you start the machine."
        } else {
            "Shut down the machine to change its hardware."
        },
    )?;
    rows(
        page,
        vec![
            choice(app, &machine, stopped, Glyph::Cpu, "Processor")?,
            choice(app, &machine, stopped, Glyph::Memory, "Memory")?,
            storage(app, &machine, stopped)?,
            network(app, &machine, stopped)?,
            super::audio::panel(app, &machine, stopped)?,
            acceleration(app, &machine, stopped)?,
            display(app, &machine, stopped)?,
            hyperv(app, &machine, stopped)?,
            clipboard_sharing(app, &machine)?,
            button_row(app, stopped, Glyph::Settings, "Basics", "Name, firmware and CPU settings.", "Edit", App::edit_basics)?,
            button_row(app, stopped, Glyph::Copy, "Guest integration", "Guest file transfers", "Edit", App::edit_integration)?,
        ],
    )?;
    section(page, "Tools")?;
    let local = !app.read(|state| state.remote);
    let mut tools = vec![
        button_row(
            app,
            matches!(machine.network, Network::Nat { .. }),
            Glyph::Folder,
            "Guest tools",
            if matches!(machine.network, Network::Nat { .. }) {
                "File sharing, clipboard and seamless applications."
            } else {
                "Guest tools require shared NAT networking."
            },
            "Attach / update guest tools",
            |app| {
                if let Some(view) = app.current() {
                    app.request(Request::SetupTransfers(view.machine.id));
                }
            },
        )?,
        button_row(
            app,
            true,
            Glyph::Disk,
            "Guest drivers and prerequisites",
            "Choose packages for the guest driver CD.",
            "Choose",
            |app| {
                if let Some(view) = app.current() {
                    app.request(Request::ListGuestPackages(view.machine.id));
                }
            },
        )?,
        button_row(
            app,
            stopped,
            Glyph::Copy,
            "Clone machine",
            "Creates independent copies of all disks.",
            "Clone",
            App::clone_machine,
        )?,
        button_row(
            app,
            true,
            Glyph::Text,
            "Activity",
            "QEMU output and serial boot messages.",
            "Show",
            |app| {
                if let Some(view) = app.current() {
                    app.request(Request::Logs(view.machine.id));
                }
            },
        )?,
        button_row(
            app,
            !stopped,
            Glyph::Speed,
            "Live disk statistics",
            "Reads block counters from the running machine.",
            "Show",
            App::disk_statistics,
        )?,
        button_row(
            app,
            !stopped,
            Glyph::Keyboard,
            "QMP monitor",
            "Send one QMP command to QEMU.",
            "Open",
            App::monitor,
        )?,
        button_row(
            app,
            stopped,
            Glyph::Text,
            "Advanced configuration",
            "Edit the machine definition as JSON.",
            "Edit",
            App::edit_definition,
        )?,
        button_row(
            app,
            true,
            Glyph::Copy,
            "Export definition",
            "Show the machine definition to copy.",
            "Show",
            App::export_definition,
        )?,
        button_row(
            app,
            stopped,
            Glyph::Trash,
            "Remove from library",
            "Disk images and snapshots are kept.",
            "Remove",
            App::remove_machine,
        )?,
    ];

    if !local {
        // The guest tools disc is built on the computer that runs the manager.
        tools.remove(0);
    } else {
        tools.insert(
            1,
            button_row(
                app,
                !stopped,
                Glyph::Copy,
                "Transfer status",
                "Check the Guest Tools connection and file queue.",
                "Show",
                |app| {
                    if let Some(view) = app.current() {
                        app.request(Request::Transfers(view.machine.id));
                    }
                },
            )?,
        );
    }
    rows(page, tools)?;
    section(page, "Workspace")?;
    let place = if local {
        "This computer"
    } else {
        "Another computer over SSH"
    };
    use crate::shortcut::Binding;
    let shortcut_row = |binding: Binding| -> UiResult<Panel> {
        let button = widgets::button(None, tr("Change"), "ql-neutral ql-small")?;
        let target = app.clone();
        button.connect_clicked(move |_| target.edit_shortcut(binding))?;
        widgets::setting(
            Some(Glyph::Keyboard),
            tr(binding.title()),
            &binding.key().label(),
            Some(OwnedWidget::new(button)),
        )
    };
    rows(
        page,
        vec![
            shortcut_row(Binding::Release)?,
            shortcut_row(Binding::Fullscreen)?,
            button_row(
                app,
                true,
                Glyph::Network,
                "Workspace",
                place,
                "Change workspace",
                App::ask_workspace,
            )?,
        ],
    )
}

fn section(page: &WidgetBox, text: &str) -> UiResult {
    let label = widgets::label(tr(text), "ql-h2")?;
    widgets::margins(&label, [0, SECTION_GAP, 0, 4])?;
    widgets::add(page, label)
}

/// A drop-down of usual amounts that always contains the current one.
fn choice(
    app: &App,
    machine: &Machine,
    enabled: bool,
    glyph: Glyph,
    title: &str,
) -> UiResult<Panel> {
    let cpu = glyph == Glyph::Cpu;
    let current = if cpu {
        machine.cpus
    } else {
        machine.memory_mib
    };
    let mut values: Vec<u32> = if cpu {
        CPUS.to_vec()
    } else {
        MEMORY_GIB.iter().map(|gib| gib * MIB_PER_GIB).collect()
    };

    if !values.contains(&current) && (!cpu || current <= MAX_CPUS) {
        values.push(current);
        values.sort_unstable();
    }
    let combo = widgets::drop_down()?;

    for value in &values {
        let text = if cpu {
            format!("{value} vCPUs")
        } else {
            format!("{} GB", f64::from(*value) / f64::from(MIB_PER_GIB))
        };
        combo.append(Some(&value.to_string()), &text)?;
    }
    combo.set_active(values.iter().position(|value| *value == current))?;
    combo.widget().set_sensitive(enabled)?;
    widgets::name(&combo, tr(title))?;
    let app = app.clone();
    let id = machine.id;
    combo.connect_changed(move |combo| {
        let index = combo.get_active().ok().flatten();
        let Some(value) = index.and_then(|index| values.get(index)) else {
            return;
        };
        if *value != current {
            let setting = if cpu {
                HardwareChange::Cpus(*value)
            } else {
                HardwareChange::Memory(*value)
            };
            app.request(Request::SetHardware { id, setting });
        }
    });
    widgets::setting(Some(glyph), tr(title), "", Some(OwnedWidget::new(combo)))
}

fn network(app: &App, machine: &Machine, stopped: bool) -> UiResult<Panel> {
    let mut detail = match &machine.network {
        Network::Nat { forwards } => {
            let mode = if machine.internet_only {
                tr("Internet only")
            } else {
                tr("Shared internet · NAT")
            };
            format!("{} · {}: {}", mode, tr("Port forwarding"), forwards.len())
        }
        Network::Bridge { name } => format!("{} · {}", tr("Host bridge"), name),
        Network::Isolated => tr("Restricted network").into(),
        Network::None => tr("Disconnected").into(),
    };
    if !machine.network_connected && !matches!(machine.network, Network::None) {
        detail.push_str(&format!(" · {}", tr("Disconnected")));
    }
    button_row(
        app,
        stopped,
        Glyph::Network,
        "Network",
        &detail,
        "Edit",
        App::edit_network,
    )
}

fn storage(app: &App, machine: &Machine, enabled: bool) -> UiResult<Panel> {
    let mut parts = Vec::new();

    for (count, name) in [
        (machine.disks.len(), "Disks"),
        (
            machine.optical.len() + usize::from(machine.iso.is_some()),
            "CDs/DVDs",
        ),
        (machine.floppies.len(), "Floppies"),
    ] {
        if count > 0 {
            parts.push(format!("{}: {count}", tr(name)));
        }
    }
    let detail = if parts.is_empty() {
        tr("No devices attached").to_owned()
    } else {
        parts.join(" · ")
    };
    button_row(
        app,
        enabled,
        Glyph::Disk,
        "Storage",
        &detail,
        "Edit storage",
        |app| {
            if let Some(view) = app.current() {
                let target = app.clone();
                app.edit_storage(&view.machine, move |machine| target.save(machine));
            }
        },
    )
}

fn display(app: &App, machine: &Machine, enabled: bool) -> UiResult<Panel> {
    let toggle = Switch::new();
    toggle.set_active(machine.single_lightning_display)?;
    toggle.widget().set_sensitive(enabled)?;
    widgets::name(&toggle, tr("One accelerated display"))?;
    let app = app.clone();
    let id = machine.id;
    toggle.on_changed(move |change| {
        if change.kind == SwitchChangeKind::Active {
            app.request(Request::SetHardware { id, setting: HardwareChange::SingleDisplay(change.current.active) });
        }
    });
    widgets::setting(Some(Glyph::Display), tr("One accelerated display"),
        tr("Use Lightning alone in the local accelerated window. Requires the Lightning display driver in the guest. Turn this off for firmware setup or driver installation."),
        Some(OwnedWidget::new(toggle)))
}

fn acceleration(app: &App, machine: &Machine, enabled: bool) -> UiResult<Panel> {
    let toggle = Switch::new();
    toggle.set_active(machine.paravirtualized)?;
    toggle.widget().set_sensitive(enabled)?;
    widgets::name(&toggle, tr("VirtIO disk & network"))?;
    let app = app.clone();
    let (id, saved) = (machine.id, machine.paravirtualized);
    let shown = toggle.downgrade();
    toggle.on_changed(move |event| {
        if event.kind != SwitchChangeKind::Active { return; }
        let Some(shown) = shown.upgrade() else { return; };
        if shown.is_active() == saved {
            return;
        }
        // Return to the saved position until the change is confirmed and stored.
        report(shown.set_active(saved).map_err(Into::into));
        let target = app.clone();
        app.confirm("Change guest drivers?", "The guest must have the destination drivers installed. Keep a snapshot before changing its boot controller.", "Continue", move || target.request(Request::SetHardware { id, setting: HardwareChange::Virtio(!saved) }));
    });
    widgets::setting(
        Some(Glyph::Speed),
        tr("Acceleration"),
        tr("VirtIO devices · Windows needs the matching guest drivers."),
        Some(OwnedWidget::new(toggle)),
    )
}

fn hyperv(app: &App, machine: &Machine, enabled: bool) -> UiResult<Panel> {
    let toggle = Switch::new();
    toggle.set_active(machine.kvm && machine.hyperv)?;
    toggle.widget().set_sensitive(enabled && machine.kvm)?;
    widgets::name(&toggle, tr("Hyper-V"))?;
    let app = app.clone();
    let (id, saved) = (machine.id, machine.hyperv);
    let shown = toggle.downgrade();
    toggle.on_changed(move |event| {
        if event.kind != SwitchChangeKind::Active { return; }
        let Some(shown) = shown.upgrade() else { return; };
        let active = shown.is_active();
        if active == saved {
            return;
        }
        if active {
            // Return to the saved position until the user confirms the HVCI note.
            report(shown.set_active(saved).map_err(Into::into));
            let target = app.clone();
            app.confirm(
                "Enable Hyper-V?",
                "Enables Hyper-V enlightenments and nested virtualization for Windows & WSL2. If you use the test-signed Lightning graphics driver, keep Memory Integrity (HVCI) off inside Windows.",
                "Continue",
                move || target.request(Request::SetHardware { id, setting: HardwareChange::HyperV(true) }),
            );
        } else {
            app.request(Request::SetHardware { id, setting: HardwareChange::HyperV(false) });
        }
    });
    let detail = if !machine.kvm {
        tr("Requires hardware CPU acceleration (KVM).")
    } else if crate::runtime::nested_kvm_enabled() == Some(false) {
        tr("Hyper-V enlightenments active; enable host nested KVM for nested Hyper-V / WSL2.")
    } else {
        tr("Hyper-V enlightenments and nested virtualization for Windows & WSL2.")
    };
    widgets::setting(
        Some(Glyph::Cpu),
        tr("Hyper-V"),
        detail,
        Some(OwnedWidget::new(toggle)),
    )
}

fn clipboard_sharing(app: &App, machine: &Machine) -> UiResult<Panel> {
    let toggle = Switch::new();
    toggle.set_active(machine.clipboard_sharing)?;
    toggle.widget().set_sensitive(
        !machine.guest_tools_disabled && matches!(machine.network, Network::Nat { .. }),
    )?;
    widgets::name(&toggle, tr("Clipboard sharing"))?;
    let app = app.clone();
    let id = machine.id;

    toggle.on_changed(move |event| {
        if event.kind != SwitchChangeKind::Active {
            return;
        }
        let enabled = event.current.active;
        app.request(Request::SetClipboardSharing { id, enabled });
    });
    widgets::setting(
        Some(Glyph::Copy),
        tr("Clipboard sharing"),
        tr("Share copied text, images, and files between this machine and your desktop."),
        Some(OwnedWidget::new(toggle)),
    )
}

fn button_row(
    app: &App,
    enabled: bool,
    glyph: Glyph,
    title: &str,
    detail: &str,
    caption: &str,
    run: impl Fn(&App) + 'static,
) -> UiResult<Panel> {
    let button = widgets::button(None, tr(caption), "ql-neutral ql-small")?;
    button.widget().set_sensitive(enabled)?;
    let app = app.clone();
    button.connect_clicked(move |_| run(&app))?;
    widgets::setting(
        Some(glyph),
        tr(title),
        tr(detail),
        Some(OwnedWidget::new(button)),
    )
}

impl App {
    pub fn choose_packages(
        &self,
        id: uuid::Uuid,
        packages: Vec<(String, String)>,
        selected: Vec<String>,
    ) -> UiResult {
        use crate::modal::{Choice, Modal};
        use hextk::check_button::CheckButton;
        let page = widgets::column(12);
        note(&page, "Select packages for the CD. Dependencies are included automatically. Installation takes place in the guest.")?;
        let mut checks = Vec::new();
        for (key, title) in packages {
            let check = CheckButton::new_empty();
            check.set_active(selected.contains(&key))?;
            widgets::name(&check, &title)?;
            let line = widgets::row(10);
            widgets::add(&line, check.clone())?;
            widgets::grow(&line, widgets::paragraph(&title, "ql-strong", 46)?)?;
            widgets::add(&page, line)?;
            checks.push((key, check));
        }
        let mut choices = vec![Choice::cancel()];
        if !selected.is_empty() {
            let app = self.clone();
            choices.push(Choice::plain("Eject CD", move || {
                app.request(Request::PrepareGuestPackages {
                    id,
                    selected: Vec::new(),
                });
                true
            }));
        }
        let app = self.clone();
        choices.push(Choice::primary("Prepare CD", move || {
            let selected: Vec<_> = checks
                .iter()
                .filter(|(_, c)| c.is_active())
                .map(|(id, _)| id.clone())
                .collect();
            if selected.is_empty() {
                app.error(tr("Select at least one package."));
                return false;
            }
            app.request(Request::PrepareGuestPackages { id, selected });
            true
        }));
        let scroll = widgets::scrolled(page)?;
        scroll.widget().set_size_request(-1, 260);
        self.show_modal(Modal::new("Guest drivers and prerequisites", scroll, choices).wide())?;
        Ok(())
    }
}
