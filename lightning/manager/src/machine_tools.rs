//! Module: lightning.manager.machine_tools
//! Purpose: Open, clone, inspect and remove machines, and change workspace.
//! Created: 2026-12-25
//! Architecture: Each tool asks its question in a dialog and sends one typed backend request.
use crate::{
    app::App,
    chooser::Pick,
    editor::{captioned, hint, FORM_GAP},
    i18n::tr,
    modal::{Choice, Modal},
    model::{Machine, Request},
    state::State,
    widgets::{self, report, UiResult},
    worker::Remote,
};
use hextk::entry::Entry;
use std::{path::PathBuf, rc::Rc};

const REMOTE_MANAGER: &str = "/opt/qemu-lightning/Binaries/bin/qemu-lightning-manager";
const REMOTE_LIBRARY: &str = "/opt/qemu-lightning/Binaries/machines";
const SAMPLE_COMMAND: &str = "{\n  \"execute\": \"query-status\",\n  \"arguments\": {}\n}";

impl App {
    pub fn open_machine(&self) {
        let app = self.clone();

        if self.read(|state| state.remote) {
            self.prompt(
                "Open VM…",
                "Path to an existing disk or Qemu definition on the remote host.",
                "",
                "Open",
                move |path| {
                    app.request(Request::OpenMachine(PathBuf::from(path)));
                    Ok(())
                },
            );
        } else {
            self.choose_path("Open VM…", Pick::Machine, move |path| {
                app.request(Request::OpenMachine(path));
            });
        }
    }

    pub fn clone_machine(&self) {
        let Some(view) = self.current() else {
            return;
        };
        let app = self.clone();
        self.prompt(
            "Clone machine",
            "Name",
            &format!("{} copy", view.machine.name),
            "Clone",
            move |name| {
                app.request(Request::Clone {
                    id: view.machine.id,
                    name,
                });
                Ok(())
            },
        );
    }

    pub fn disk_statistics(&self) {
        self.monitor_command("query-blockstats".into(), serde_json::json!({}));
    }

    fn monitor_command(&self, command: String, arguments: serde_json::Value) {
        if let Some(view) = self.current() {
            self.request(Request::Monitor {
                id: view.machine.id,
                command,
                arguments,
            });
        }
    }

    pub fn monitor(&self) {
        let app = self.clone();
        let run = Rc::new(move |text: String| {
            let value: serde_json::Value =
                serde_json::from_str(&text).map_err(|error| error.to_string())?;
            let command = value["execute"]
                .as_str()
                .ok_or_else(|| "Missing execute field".to_owned())?;
            let arguments = value
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            app.monitor_command(command.to_owned(), arguments);
            Ok(())
        });
        self.text("QMP monitor", SAMPLE_COMMAND, Some(("Run", run)));
    }

    pub fn edit_definition(&self) {
        let Some(view) = self.current() else {
            return;
        };
        let id = view.machine.id;
        let app = self.clone();
        let save = Rc::new(move |text: String| {
            let machine: Machine =
                serde_json::from_str(&text).map_err(|error| error.to_string())?;

            if machine.id != id {
                return Err("Keep this machine's identity unchanged.".to_owned());
            }
            machine.validate().map_err(|error| format!("{error:#}"))?;
            app.save(machine);
            Ok(())
        });
        self.text(
            "Advanced configuration",
            &definition(&view.machine),
            Some(("Apply", save)),
        );
    }

    pub fn export_definition(&self) {
        if let Some(view) = self.current() {
            self.text(
                "Machine definition · copy to export",
                &definition(&view.machine),
                None,
            );
        }
    }

    pub fn remove_machine(&self) {
        let Some(view) = self.current() else {
            return;
        };
        let app = self.clone();
        self.confirm(
            "Remove from this library?",
            "The machine must be shut down. Disk images and snapshots will be preserved.",
            "Remove",
            move || app.request(Request::Remove(view.machine.id)),
        );
    }

    pub fn ask_workspace(&self) {
        if self.read(State::any_active) {
            self.error("Shut down the VMs in this workspace before changing workspace.");
            return;
        }
        report(self.open_workspace());
    }

    fn open_workspace(&self) -> UiResult {
        let host = Entry::new("")?;
        host.set_placeholder_text(Some("user@host"))?;
        self.accept_on_enter(&host);
        let executable = Entry::new(REMOTE_MANAGER)?;
        let directory = Entry::new(REMOTE_LIBRARY)?;
        let form = widgets::column(FORM_GAP);
        hint(
            &form,
            "Leave the host empty for this computer. Remote hosts need the same Qemu manager installed and working SSH keys.",
        )?;
        captioned(&form, "SSH host", host.clone())?;
        captioned(&form, "Remote manager location", executable.clone())?;
        captioned(&form, "Remote library location", directory.clone())?;
        let app = self.clone();
        let first = host.clone();
        let connect = Choice::primary("Connect", move || {
            let text = |entry: &Entry| entry.get_text().unwrap_or_default().trim().to_owned();
            let host = text(&first);
            let remote = (!host.is_empty()).then(|| Remote {
                host,
                executable: text(&executable),
                directory: text(&directory),
            });
            app.change_workspace(remote);
            true
        });
        self.show_modal(
            Modal::new("Change workspace", form, vec![Choice::cancel(), connect])
                .wide()
                .focused(host),
        )?;
        Ok(())
    }
}

/// The saved form of a machine, as people read and edit it.
fn definition(machine: &Machine) -> String {
    serde_json::to_string_pretty(machine)
        .unwrap_or_else(|error| format!("{}: {error}", tr("Needs attention")))
}
