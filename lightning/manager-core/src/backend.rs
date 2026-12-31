//! Module: lightning.manager.backend
//! Purpose: Implement VM lifecycle, storage and snapshots without libvirt.
//! Created: 2026-10-08
//! Architecture: Worker owns this state; the interface thread receives plain replies.
use crate::{
    model::*,
    runtime::Runtime,
    storage::{self, Store},
    transfers::{inbox::Inbox, Bridge, NullPhotoDecoder, PhotoDecoder},
};
use anyhow::{bail, ensure, Context, Result};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Weak},
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

const STOP_TIMEOUT: Duration = Duration::from_secs(120);
const STOP_POLL: Duration = Duration::from_millis(50);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(SHUTDOWN_GRACE_SECONDS);

pub struct Backend {
    pub drag_registry: crate::drag::Registry,
    pub photo_decoder: Arc<dyn PhotoDecoder>,
    pub host_clipboard: Option<Arc<dyn crate::clipboard::HostClipboard>>,
    pub store: Store,
    pub runtime: Runtime,
    bridges: std::collections::HashMap<Uuid, Weak<Bridge>>,
}

impl Backend {
    pub fn new(data: &Path, binaries: PathBuf) -> Result<Self> {
        let store = Store::open(data)?;
        let runtime = Runtime::new(binaries, &store.root)?;
        Ok(Self {
            drag_registry: Default::default(),
            photo_decoder: Arc::new(NullPhotoDecoder),
            host_clipboard: None,
            store,
            runtime,
            bridges: std::collections::HashMap::new(),
        })
    }

    pub fn machine(&self, id: Uuid) -> Result<Machine> {
        self.store
            .catalog
            .machines
            .iter()
            .find(|m| m.id == id)
            .cloned()
            .context("VM no longer exists in this library")
    }

    pub fn directory(&self, machine: &Machine) -> PathBuf {
        self.store.root.join(machine.id.to_string())
    }

    pub fn machine_owner_uid(&self, machine: &Machine) -> u32 {
        if let Some(uid) = machine.owner_uid {
            return uid;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let uid_of = |path: &Path| fs::symlink_metadata(path).ok().map(|m| m.uid());
            if let Some(uid) = uid_of(&self.directory(machine)) {
                return uid;
            }
            if let Some(uid) = machine.disks.first().and_then(|d| uid_of(&d.path)) {
                return uid;
            }
            if let Some(uid) = uid_of(&self.store.root.join("machines.json")) {
                return uid;
            }
            if let Some(uid) = uid_of(&self.store.root) {
                return uid;
            }
        }
        current_uid()
    }

    pub fn user_owns(&self, machine: &Machine) -> bool {
        self.machine_owner_uid(machine) == current_uid()
    }

    fn ensure_user_owns(&self, machine: &Machine) -> Result<()> {
        ensure!(
            self.user_owns(machine),
            "This virtual machine belongs to another user."
        );
        Ok(())
    }
    fn image_tool(&self) -> PathBuf {
        self.runtime.binaries.join("bin/qemu-img")
    }

    // Serialize the stopped check, media preparation and launch for this VM
    // only. A second window must not rewrite the CD or unlink active sockets.
    fn reserve_vm(&self, machine: &Machine) -> Result<fs::File> {
        let directory = self.directory(machine);
        fs::create_dir_all(&directory)?;
        let file = fs::File::options().read(true).write(true).create(true)
            .truncate(false).open(directory.join("session.lock"))?;
        // QEMU may already have exited while its reaper is still closing
        // helper sockets. Allow a brief handoff without ever stealing a lock.
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(std::fs::TryLockError::WouldBlock) => {
                    ensure!(
                        Instant::now() < deadline && !self.runtime.alive(machine)?,
                        "This VM is starting or running in another window. Wait for it to stop and try again."
                    );
                    thread::sleep(STOP_POLL);
                }
                Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
            }
        }
    }

    // Only Start creates a live bridge. Observers, including application
    // polling and console connections, cannot take a stopped VM's port.
    fn start_bridge(&mut self, machine: &Machine) -> Result<Arc<Bridge>> {
        let root = self.directory(machine).join("transfers");
        let opened = match &self.host_clipboard {
            Some(clipboard) => Bridge::open_with_backends(root, self.photo_decoder.clone(), clipboard.clone()),
            None => Bridge::open_with_decoder(root, self.photo_decoder.clone()),
        };
        let bridge = match opened {
            Ok(bridge) => Arc::new(bridge),
            Err(error) if is_addr_in_use(&error) => {
                bail!("The Guest Tools port is busy. Close idle Qemu Lightning windows from older versions and try again.")
            }
            Err(error) => return Err(error),
        };
        self.drag_registry
            .lock()
            .map_err(|_| anyhow::anyhow!("Drag registry unavailable"))?
            .insert(machine.id, Arc::downgrade(&bridge.drag));
        *bridge.drag.console.lock().unwrap() = self.runtime.accelerated_display()
            .then(|| self.runtime.socket(machine, "qmp"));
        bridge.set_clipboard_enabled(machine.clipboard_sharing);
        self.bridges.insert(machine.id, Arc::downgrade(&bridge));
        Ok(bridge)
    }

    fn bridge(&self, machine: &Machine) -> Result<Arc<Bridge>> {
        ensure!(self.runtime.alive(machine)?, "Start Windows and install guest tools first.");
        self.bridges.get(&machine.id).and_then(Weak::upgrade).context(
            "Guest tools are managed by the Qemu-Lightning window that started this VM.",
        )
    }

    fn guest_packages_root(&self) -> PathBuf {
        self.runtime
            .binaries
            .join("share/qemu-lightning/guest-packages")
    }

    fn prepare_guest_packages(&self, machine: &Machine, selected: &[String]) -> Result<String> {
        let root = self.guest_packages_root();
        let catalog = lightning_guest_packages::Catalog::load(&root)?;
        let resolved = catalog.resolve(selected)?;
        let label = resolved.last().map(|p| p.label.clone()).unwrap_or_default();
        let setup = self.runtime.binaries.join(format!(
            "share/qemu-lightning/GuestPackageSetup-{}.exe",
            resolved[0].arch
        ));
        lightning_guest_packages::prepare(
            &root,
            selected,
            &setup,
            &self.directory(machine).join("guest-packages/setup.iso"),
        )?;
        Ok(label)
    }

    fn prepare_transfer_cd(&self, machine: &Machine, live: Option<&Bridge>, force: bool) -> Result<()> {
        ensure!(
            matches!(machine.network, Network::Nat { .. }),
            "Guest tools require shared NAT networking."
        );
        let tools = self.runtime.binaries.join("share/qemu-lightning");
        let root = self.directory(machine).join("transfers");
        let config = match live {
            Some(bridge) => bridge.configuration(),
            None => Bridge::setup_configuration(&root)?,
        };
        crate::transfer_cd::prepare(&tools, &root, config, force)
    }

    // device_del is asynchronous. Never mount a disk while QEMU still owns it.
    fn release_usb(&self, machine: &Machine, device: &UsbDevice) -> Result<bool> {
        let mut qmp = self.runtime.qmp(machine)?;
        let key = usb_id(device);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut requested = false;
        loop {
            let children = qmp.execute("qom-list", json!({"path":"/machine/peripheral"}))?;
            if !children.as_array().context("Invalid QOM list")?.iter().any(|c| c["name"] == key) {
                return Ok(requested);
            }
            if !requested {
                qmp.execute("device_del", json!({"id": key}))?;
                requested = true;
            }
            ensure!(Instant::now() < deadline, "The guest has not released the USB drive yet.");
            thread::sleep(STOP_POLL);
        }
    }

    fn share_usb(&mut self, machine: &Machine, device: &UsbDevice, running: bool, options: ShareOptions) -> Result<Reply> {
        ensure!(self.runtime.share_choices(machine, false).resolve(options).is_some(),
            "Sharing options changed. Refresh USB devices.");
        let id = machine.id;
        let _reservation = if running { None } else { Some(self.reserve_vm(machine)?) };
        let active = if running { self.runtime.active_share(machine)? } else { None };
        if active.is_some() {
            ensure!(machine.shared_usb.as_ref().is_some_and(|d| crate::usb::same_device(d, device))
                && active == machine.shared_folder, "Shut down the VM before replacing its active share.");
        }
        let released = running && self.release_usb(machine, device)?;
        let mounted = crate::usb::mount_for_sharing(device);
        if released && mounted.is_err() {
            // The kernel may have mounted it even if verification failed. Do not
            // reattach a potentially mounted filesystem for exclusive access.
            self.store.edit_machine(id, |m| {
                m.usb_devices.retain(|old| !crate::usb::same_device(old, device));
                Ok(())
            })?;
        }
        let (live, path) = mounted?;
        self.store.edit_machine(id, |m| {
            m.usb_devices.retain(|old| !crate::usb::same_device(old, &live)
                && usb_id(old) != usb_id(&live));
            m.shared_folder = Some(path.clone());
            m.remember_usb_options(&live, options);
            m.shared_usb = Some(live);
            m.usb_share = Some(options);
            Ok(())
        })?;
        if active.as_ref() == Some(&path) && machine.guest_agent && options.auto_mount {
            let updated = self.machine(id)?;
            if let Ok(Some(share)) = self.runtime.guest_share(&updated) {
                self.spawn_usb_mount(&updated, share);
            }
        }
        Ok(Reply::Done("USB sharing updated.".into()))
    }

    pub fn handle(&mut self, request: Request) -> Result<Reply> {
        // Runtime controls and display access only need an atomic snapshot.
        // Start can update guest tools and media, so it still needs preflight.
        match &request {
            Request::List | Request::SetMuted { .. } | Request::Console(_) | Request::Logs(_) | Request::CloseWorkspace { .. }
            | Request::BeginShutdown(_) | Request::PowerOffWorkspace
            | Request::Action {
                action: Action::Pause | Action::Resume | Action::Shutdown | Action::Reset | Action::PowerOff,
                ..
            }
            | Request::Applications { .. } | Request::Transfers(_) | Request::DropFiles { .. }
            | Request::ListGuestPackages(_) | Request::GuestPackages(_) | Request::UsbDevices(_)
            | Request::Snapshots(_) | Request::InspectDisk(_) | Request::OpenMachine(_) => {
                self.store.reload()?
            }
            _ => self.store.reload_for_update()?,
        }
        match request {
            Request::BeginShutdown(id) => {
                let machines = match id {
                    Some(id) => {
                        let machine = self.machine(id)?;
                        self.ensure_user_owns(&machine)?;
                        vec![machine]
                    }
                    None => self.owned_machines(),
                };
                for machine in &machines {
                    if self.runtime.alive(machine)? {
                        self.request_power(machine, false)?;
                    }
                }
                Ok(Reply::Done("Shutdown requested.".into()))
            }
            Request::PowerOffWorkspace => {
                self.close_workspace(true, false)?;
                Ok(Reply::Done("VMs powered off.".into()))
            }
            Request::CloseWorkspace { force } => self.close_workspace(force, true),
            Request::Applications { id, change, inputs } => {
                let machine = self.machine(id)?;
                self.ensure_user_owns(&machine)?;
                ensure!(machine.file_transfers, "Attach guest tools, then run QemuGuestSetup.exe in Windows.");
                let bridge = self.bridge(&machine)?;
                let live = Arc::downgrade(&bridge.applications);
                let data = bridge.applications.lock()
                    .map_err(|_| anyhow::anyhow!("Application state unavailable"))?
                    .snapshot(change, inputs)?;
                Ok(Reply::Applications { id, data, live })
            }
            Request::SetUsbStorageMode { id, device, mode, share } => {
                let machine = self.machine(id)?;
                self.ensure_user_owns(&machine)?;
                let running = self.runtime.alive(&machine)?;
                let live_scan = crate::usb::scan().unwrap_or_default();
                let owns_share = machine.shared_usb.as_ref()
                    .is_some_and(|saved| crate::usb::same_device(saved, &device));

                match mode {
                    crate::model::UsbStorageMode::HostOnly => {
                        let mounts_to_clear: Vec<PathBuf> = live_scan
                            .iter()
                            .find(|h| crate::usb::same_device(&h.device, &device))
                            .map(|h| h.device.mount_points.clone())
                            .unwrap_or_else(|| device.mount_points.clone());

                        if running {
                            ensure!(!self.runtime.active_share(&machine)?.is_some_and(|p| owns_share || mounts_to_clear.contains(&p)),
                                "Shut down the VM before removing its active share.");
                            self.release_usb(&machine, &device)?;
                        }
                        self.store.edit_machine(id, |m| {
                            m.usb_devices.retain(|old| {
                                !crate::usb::same_device(old, &device) && usb_id(old) != usb_id(&device)
                            });
                            if let Some(shared) = &m.shared_folder {
                                if mounts_to_clear.contains(shared)
                                    || owns_share
                                {
                                    if let Some(options) = m.usb_share {
                                        m.remember_usb_options(&device, options);
                                    }
                                    m.shared_folder = None;
                                    m.shared_usb = None;
                                    m.usb_share = None;
                                }
                            }
                            m.validate()
                        })?;
                        Ok(Reply::Done("Storage drive returned to host only.".into()))
                    }
                    crate::model::UsbStorageMode::SharedSmb => {
                        let verified = crate::usb::check(&live_scan, &device)?;
                        ensure!(verified.device.is_storage, "Select a USB storage drive.");
                        self.share_usb(&machine, &verified.device, running, share.unwrap_or_default())
                    }
                    crate::model::UsbStorageMode::GuestOnly => {
                        let verified = crate::usb::check(&live_scan, &device)?;
                        validate_usb_access(&verified.device)?;
                        let mounts_to_clear = verified.device.mount_points.clone();

                        if running {
                            ensure!(!self.runtime.active_share(&machine)?.is_some_and(|p| owns_share || mounts_to_clear.contains(&p)),
                                "Shut down the VM to release its active share before exclusive USB capture.");
                        }

                        // Flush writes and safely unmount every affected volume before exclusive capture.
                        crate::usb::unmount_storage_device(&verified.device)?;

                        let target = verified.device.clone();
                        let update = |m: &mut Machine| {
                            m.usb_devices.retain(|old| {
                                !crate::usb::same_device(old, &target) && usb_id(old) != usb_id(&target)
                            });
                            m.usb_devices.push(target.clone());
                            if let Some(shared) = &m.shared_folder {
                                if mounts_to_clear.contains(shared)
                                    || owns_share
                                {
                                    if let Some(options) = m.usb_share {
                                        m.remember_usb_options(&device, options);
                                    }
                                    m.shared_folder = None;
                                    m.shared_usb = None;
                                    m.usb_share = None;
                                }
                            }
                            m.validate()
                        };
                        if running {
                            update(&mut machine.clone())?;
                            let mut qmp = self.runtime.qmp(&machine)?;
                            qmp.execute(
                                "device_add",
                                json!({
                                    "driver": "usb-host",
                                    "id": usb_id(&target),
                                    "hostbus": target.bus,
                                    "hostaddr": target.address,
                                    "vendorid": target.vendor,
                                    "productid": target.product
                                }),
                            )?;
                        }
                        self.store.edit_machine(id, update)?;
                        Ok(Reply::Done(
                            if running {
                                "Drive safely unmounted and captured exclusively by the VM."
                            } else {
                                "Drive saved for exclusive VM capture on next start."
                            }
                            .into(),
                        ))
                    }
                }
            }
            Request::CaptureUsb {
                id,
                device,
                capture,
            } => {
                let machine = self.machine(id)?;
                self.ensure_user_owns(&machine)?;
                let running = self.runtime.alive(&machine)?;
                let update = |machine: &mut Machine| {
                    machine.usb_devices.retain(|old| usb_id(old) != usb_id(&device));
                    if capture {
                        machine.usb_devices.push(device.clone());
                    }
                    machine.validate()
                };
                if capture {
                    validate_usb_access(&device)?;
                }
                if running {
                    update(&mut machine.clone())?;
                    let mut qmp = self.runtime.qmp(&machine)?;

                    if capture {
                        qmp.execute(
                            "device_add",
                            json!({
                                "driver": "usb-host",
                                "id": usb_id(&device),
                                "hostbus": device.bus,
                                "hostaddr": device.address,
                                "vendorid": device.vendor,
                                "productid": device.product
                            }),
                        )?;
                    } else {
                        // Startup skips unplugged and reserved devices. These
                        // selections can still be removed while running.
                        let children = qmp.execute("qom-list", json!({"path":"/machine/peripheral"}))?;
                        let key = usb_id(&device);
                        if children.as_array().context("Invalid QOM list")?.iter()
                            .any(|child| child["name"] == key)
                        {
                            qmp.execute("device_del", json!({"id":key}))?;
                        }
                    }
                }
                self.store.edit_machine(id, update)?;
                Ok(Reply::Done(
                    if running {
                        if capture {
                            "USB capture requested; startup selection saved. Check the guest and Activity log for device availability."
                        } else {
                            "USB release requested; removed from startup selection."
                        }
                    } else {
                        "USB startup selection saved."
                    }
                    .into(),
                ))
            }
            Request::SetMuted { id, muted } => {
                let machine = self.machine(id)?;
                self.ensure_user_owns(&machine)?;
                ensure!(machine.audio.output && self.runtime.alive(&machine)?, "Audio unavailable");
                self.runtime.qmp(&machine)?.execute(
                    "qom-set", json!({"path":"/","property":"x-lightning-muted","value":muted}),
                )?;
                self.handle(Request::List)
            }
            Request::SetNetwork { id, connected } => {
                let mut machine = self.machine(id)?;
                self.ensure_user_owns(&machine)?;
                ensure!(
                    !matches!(machine.network, Network::None),
                    "Add a network adapter in Settings first."
                );
                if self.runtime.alive(&machine)? {
                    self.runtime
                        .qmp(&machine)?
                        .execute("set_link", json!({"name":"net0", "up":connected}))?;
                }
                machine.network_connected = connected;
                self.store.save(machine)?;
                self.handle(Request::List)
            }
            Request::SetClipboardSharing { id, enabled } => {
                let mut machine = self.machine(id)?;
                self.ensure_user_owns(&machine)?;
                machine.clipboard_sharing = enabled;
                self.store.save(machine.clone())?;
                if let Some(bridge) = self.bridges.get(&machine.id).and_then(Weak::upgrade) {
                    bridge
                        .set_clipboard_enabled(machine.clipboard_sharing && machine.file_transfers);
                }
                self.handle(Request::List)
            }
            Request::SetHardware { id, setting } => {
                self.ensure_user_owns(&self.machine(id)?)?;
                let runtime = &self.runtime;
                self.store.edit_machine(id, |machine| {
                    runtime.stopped(machine)?;
                    match setting {
                        HardwareChange::Audio(change) => change.apply(machine),
                        HardwareChange::SingleDisplay(on) => machine.single_lightning_display = on,
                        HardwareChange::Cpus(n) => machine.cpus = n,
                        HardwareChange::Memory(mib) => machine.memory_mib = mib,
                        HardwareChange::Virtio(on) => machine.paravirtualized = on,
                        HardwareChange::HyperV(on) => machine.hyperv = on,
                    }
                    Ok(())
                })?;
                Ok(Reply::Done(
                    "Settings saved. They apply at the next start.".into(),
                ))
            }
            Request::ListGuestPackages(id) => {
                let machine = self.machine(id)?;
                let catalog = lightning_guest_packages::Catalog::load(&self.guest_packages_root())
                    .context("No valid guest driver catalog is installed.")?;
                Ok(Reply::GuestPackageChoices {
                    id,
                    packages: catalog.choices(),
                    selected: machine.guest_packages,
                })
            }
            Request::GuestPackages(id) => {
                let machine = self.machine(id)?;
                let catalog = lightning_guest_packages::Catalog::load(&self.guest_packages_root())
                    .context("No valid guest driver catalog is installed. Add a catalog before preparing drivers")?;
                let hint = format!("{} {}", machine.name, machine.description);
                let selected = vec![catalog
                    .default_package_id(&hint)
                    .context("The guest driver catalog contains no packages.")?
                    .to_owned()];
                self.handle(Request::PrepareGuestPackages { id, selected })
            }
            Request::PrepareGuestPackages { id, selected } => {
                let mut machine = self.machine(id)?;
                self.ensure_user_owns(&machine)?;
                let running = self.runtime.alive(&machine)?;
                machine.guest_packages = selected;
                machine.validate()?;
                let prepared = !machine.guest_packages.is_empty();
                let label = if prepared {
                    self.prepare_guest_packages(&machine, &machine.guest_packages)?
                } else {
                    String::new()
                };
                if running {
                    let iso = self.directory(&machine).join("guest-packages/setup.iso");
                    self.runtime.qmp(&machine)?.set_installer_media(
                        "guest-package-cd",
                        prepared.then_some(iso.as_path()),
                    )?;
                }
                self.store.save(machine)?;
                Ok(Reply::GuestPackageNotice(if prepared && running {
                    format!(
                        "Guest drivers CD attached\n\nOpen the QEMU_PACKAGES drive in the running guest and run GuestPackageSetup.exe as administrator{}. The installer will tell you if Windows needs to restart.",
                        if label.is_empty() { String::new() } else { format!(" to install {label}") }
                    )
                } else if prepared {
                    format!(
                        "Guest drivers CD ready for startup\n\nStart the guest, open the QEMU_PACKAGES drive and run GuestPackageSetup.exe as administrator{}. The installer will tell you if Windows needs to restart.",
                        if label.is_empty() { String::new() } else { format!(" to install {label}") }
                    )
                } else if running {
                    "Guest package CD ejected.".into()
                } else {
                    "Guest package media disabled.".into()
                }))
            }
            Request::SetupTransfers(id) => {
                let machine = self.machine(id)?;
                self.ensure_user_owns(&machine)?;
                let running = self.runtime.alive(&machine)?;
                let _reservation = if running { None } else { Some(self.reserve_vm(&machine)?) };
                // Reconnecting the display does not transfer ownership of the
                // bridge. Only its existing configuration is needed on the CD.
                // Serialize replacement and insertion across manager windows.
                let directory = self.directory(&machine);
                fs::create_dir_all(&directory)?;
                let media = fs::File::options().read(true).write(true).create(true)
                    .truncate(false).open(directory.join("guest-tools.lock"))?;
                media.try_lock().context("Another window is updating the Guest Tools CD")?;
                let bridge = self.bridges.get(&id).and_then(Weak::upgrade);
                self.prepare_transfer_cd(&machine, bridge.as_deref(), true)?;
                if running {
                    let iso = self.directory(&machine).join("transfers/helper.iso");
                    self.runtime
                        .qmp(&machine)?
                        .set_installer_media("transfer-cd", Some(&iso))?;
                }
                self.store.edit_machine(id, |vm| {
                    vm.file_transfers = true;
                    vm.guest_tools_disabled = false;
                    Ok(())
                })?;
                let mut message = if running {
                    "Guest setup CD attached\n\nOpen the QEMU_TRANSFERS drive in Windows File Explorer."
                } else {
                    "Guest setup CD ready for startup\n\nStart Windows, then open the QEMU_TRANSFERS drive in File Explorer."
                }
                .to_owned();
                message.push_str("\n\nRun QemuGuestSetup.exe to install or update the per-user sharing tools. Graphics drivers are installed separately.");
                if running {
                    message.push_str("\n\nIf file sharing was disabled when the VM started, shut down and start the VM again to enable it.");
                }
                Ok(Reply::Done(message))
            }
            Request::Transfers(id) => {
                let machine = self.machine(id)?;
                let running = machine.file_transfers && self.runtime.alive(&machine)?;
                let bridge = self.bridges.get(&id).and_then(Weak::upgrade);
                let managed_elsewhere = running && bridge.is_none();
                let (connected, received, queued) = match bridge {
                    Some(bridge) if running => bridge.status()?,
                    _ if machine.file_transfers && !running => {
                        let inbox = Inbox::queue_only(self.directory(&machine).join("transfers"))?;
                        (false, inbox.list_received()?, inbox.pending_count()?)
                    }
                    _ => (false, Vec::new(), 0),
                };
                Ok(Reply::Transfers {
                    id,
                    managed_elsewhere,
                    enabled: machine.file_transfers,
                    connected,
                    received,
                    queued,
                })
            }
            Request::DropFiles { id, window, paths, x, y } => {
                let machine = self.machine(id)?;
                self.ensure_user_owns(&machine)?;
                ensure!(
                    machine.file_transfers && self.runtime.alive(&machine)?,
                    "Start Windows and install guest tools first."
                );
                if let Some(bridge) = self.bridges.get(&machine.id).and_then(Weak::upgrade) {
                    ensure!(bridge.status()?.0, "Windows guest tools are not connected.");
                    if let Some(window) = window {
                        bridge.queue_window_drop(window, &paths, x, y)?;
                    } else {
                        bridge.queue_drop(&paths, x, y)?;
                    }
                } else {
                    ensure!(window.is_none(), "The shared application session has ended.");
                    Bridge::forward_drop(
                        &self.directory(&machine).join("transfers"),
                        &paths,
                        x,
                        y,
                    )?;
                }
                Ok(Reply::Done(
                    "Items queued for the Windows drop target.".into(),
                ))
            }
            Request::SendFiles { id, paths } => {
                let machine = self.machine(id)?;
                self.ensure_user_owns(&machine)?;
                ensure!(machine.file_transfers, "Set up guest file transfers first.");
                // Offline queueing needs only the on-disk inbox. Keep the
                // existing owner check for deliveries to a live guest.
                if self.runtime.alive(&machine)? {
                    self.bridge(&machine)?;
                }
                let inbox = Inbox::queue_only(self.directory(&machine).join("transfers"))?;
                let mut sent = 0;

                for path in paths {
                    if let Err(error) = inbox.queue_file(&path) {
                        anyhow::bail!(
                            "{sent} files queued; stopped at {}: {error:#}",
                            path.display()
                        );
                    }
                    sent += 1;
                }
                Ok(Reply::Done(format!(
                    "Queued {sent} file(s). The guest helper saves them in Downloads\\Qemu."
                )))
            }
            Request::UsbDevices(id) => {
                let machine = self.machine(id)?;
                let running = self.runtime.alive(&machine)?;
                let mut devices = Vec::new();
                let mut reserved = Vec::new();
                for host in crate::usb::scan()? {
                    if host.reserved {
                        reserved.push(usb_id(&host.device));
                    }
                    devices.push(host.device);
                }
                // The UI merges saved devices from machine.usb_devices separately.
                // Only live scan results may offer a new mount.
                Ok(Reply::UsbDevices {
                    sharing: self.runtime.share_choices(&machine, running),
                    machine,
                    devices,
                    reserved,
                    running,
                })
            }
            Request::List => {
                let mut views = Vec::new();

                for machine in &self.store.catalog.machines {
                    let user_owned = self.user_owns(machine);
                    let mut muted = None;
                    let (state, details) = if user_owned && self.runtime.alive(machine)? {
                        match self
                            .runtime
                            .qmp(machine)
                            .and_then(|mut q| {
                                let status = q.execute("query-status", json!({}))?;
                                if machine.audio.output {
                                    muted = q.execute("qom-get", json!({
                                        "path":"/", "property":"x-lightning-muted"
                                    })).ok().and_then(|v| v.as_bool());
                                }
                                Ok(status)
                            })
                        {
                            Ok(status) => (
                                status["status"].as_str().unwrap_or("unknown").to_string(),
                                String::new(),
                            ),
                            Err(error) if is_qmp_disconnect(&error) => {
                                // QEMU closes QMP shortly before the process exits; wait briefly
                                // so normal guest shutdown transitions cleanly to "stopped" or
                                // "stopping" instead of flashing "unresponsive" ("Needs attention").
                                let deadline = Instant::now() + Duration::from_millis(250);
                                let mut exited = !self.runtime.alive(machine)?;
                                while !exited && Instant::now() < deadline {
                                    thread::sleep(Duration::from_millis(25));
                                    exited = !self.runtime.alive(machine)?;
                                }
                                if exited {
                                    ("stopped".into(), String::new())
                                } else {
                                    ("stopping".into(), String::new())
                                }
                            }
                            Err(error) => ("unresponsive".into(), format!("{error:#}")),
                        }
                    } else {
                        ("stopped".into(), String::new())
                    };
                    views.push(View {
                        muted,
                        owned: user_owned && self.runtime.owns(machine.id),
                        user_owned,
                        machine: machine.clone(),
                        state,
                        details,
                    });
                }
                Ok(Reply::Machines(views))
            }
            Request::Save(mut machine) => {
                if let Ok(old) = self.machine(machine.id) {
                    self.ensure_user_owns(&old)?;
                    self.runtime.stopped(&old)?;
                    if machine.owner_uid.is_none() {
                        machine.owner_uid = old.owner_uid.or_else(|| Some(self.machine_owner_uid(&old)));
                    }
                } else if machine.owner_uid.is_none() {
                    machine.owner_uid = Some(current_uid());
                }
                machine.validate()?;
                self.store.save(machine)?;
                Ok(Reply::Done(
                    "Settings saved. They apply at the next start.".into(),
                ))
            }
            Request::Create {
                mut machine,
                disk_gib,
            } => {
                machine.owner_uid = Some(current_uid());
                machine.validate()?;
                ensure!(
                    self.machine(machine.id).is_err(),
                    "VM identity already exists"
                );
                if machine.disks.is_empty() && disk_gib > 0 {
                    ensure!(disk_gib <= 65536, "Disk capacity is too large");
                    let directory = self.directory(&machine);
                    fs::create_dir_all(&directory)?;
                    let disk = directory.join("system.qcow2");
                    ensure!(
                        !disk.exists(),
                        "New disk destination already exists; nothing overwritten."
                    );
                    storage::image_command(
                        &self.image_tool(),
                        &["create", "-f", "qcow2"],
                        &[&disk, Path::new(&format!("{disk_gib}G"))],
                    )?;
                    machine.disks.push(Disk {
                        kind: crate::model::DiskKind::Hdd,
                        path: disk.clone(),
                        format: "qcow2".into(),
                        read_only: false,
                    });
                    if let Err(error) = self.store.save(machine) {
                        let _ = fs::remove_file(disk);
                        return Err(error);
                    }
                } else {
                    self.store.save(machine)?;
                }
                Ok(Reply::Done(
                    "Virtual machine created. Attach installation media and press Start.".into(),
                ))
            }
            Request::Action { id, action } => {
                let mut machine = self.machine(id)?;
                self.ensure_user_owns(&machine)?;

                if matches!(action, Action::Start) {
                    if self.runtime.alive(&machine)? {
                        return Ok(Reply::Done("Connected to running VM.".into()));
                    }
                    let reservation = self.reserve_vm(&machine)?;
                    self.runtime.stopped(&machine)?;
                    let mut bridge = None;
                    // Bundle the tools on a private, per-VM CD for NAT guests.
                    // Explicitly enabled guests must never fall back to an old helper.iso
                    // when the current installation is missing either Windows binary.
                    let available = self.runtime.binaries.join("share/qemu-lightning/QemuGuestSetup.exe").is_file();
                    if machine.attach_guest_tools(available) {
                        bridge = Some(self.start_bridge(&machine)?);
                        self.prepare_transfer_cd(&machine, bridge.as_deref(), false)?;
                        if !machine.file_transfers {
                            machine.file_transfers = true;
                            self.store.save(machine.clone())?;
                        }
                    } else if machine.file_transfers {
                        // Repair definitions saved before the editor handled NAT transitions.
                        machine.file_transfers = false;
                        self.store.save(machine.clone())?;
                    }
                    if !machine.guest_packages.is_empty() {
                        self.prepare_guest_packages(&machine, &machine.guest_packages)?;
                    }
                    // Tuple fields drop in order: release the listener before
                    // permitting a subsequent start in another manager.
                    if let Some(saved) = machine.shared_usb.as_ref().filter(|_| {
                        machine.usb_share.is_some_and(|o| o.auto_mount &&
                            self.runtime.share_choices(&machine, false).resolve(o).is_some())
                    }) {
                        // A reconnect can change the bus address. Only remount a
                        // unique live serial match, using its current address.
                        if let Some(live) = crate::usb::reconnect_target(saved, &crate::usb::scan()?) {
                            // Launch independently checks both identity and the original path.
                            let _ = crate::usb::mount_for_sharing(live);
                        }
                    }
                    self.runtime.launch_with_guard(&machine, &self.directory(&machine), (bridge, reservation))?;
                    if machine.guest_agent {
                        if let Ok(Some(share)) = self.runtime.guest_share(&machine) {
                            self.spawn_usb_mount(&machine, share);
                        }
                    }
                } else {
                    let command = match action {
                        Action::Pause => "stop",
                        Action::Resume => "cont",
                        Action::Shutdown => "system_powerdown",
                        Action::Reset => "system_reset",
                        Action::PowerOff => "quit",
                        Action::Start => unreachable!(),
                    };
                    let mut qmp = self.runtime.qmp(&machine)?;

                    if matches!(action, Action::Shutdown)
                        && qmp.execute("query-status", json!({}))?["status"] == "paused"
                    {
                        qmp.execute("cont", json!({}))?;
                    }
                    if matches!(action, Action::PowerOff) {
                        qmp.power_off()?;
                    } else {
                        qmp.execute(command, json!({}))?;
                    }
                    if matches!(action, Action::PowerOff | Action::Shutdown) {
                        let start = Instant::now();

                        while self.runtime.alive(&machine)? {
                            if matches!(action, Action::Shutdown) {
                                ensure!(
                                    start.elapsed() < SHUTDOWN_TIMEOUT,
                                    "{SHUTDOWN_BLOCKED}: {}",
                                    machine.name
                                );
                            } else {
                                ensure!(start.elapsed() < STOP_TIMEOUT, "QEMU has not exited yet");
                            }
                            thread::sleep(STOP_POLL);
                        }
                        self.runtime.reap_machine(machine.id);
                    }
                }
                Ok(Reply::Done(
                    if matches!(action, Action::Shutdown) {
                        "VM shut down."
                    } else {
                        "VM action completed."
                    }
                    .into(),
                ))
            }
            Request::Remove(id) => {
                let machine = self.machine(id)?;
                self.ensure_user_owns(&machine)?;
                self.runtime.stopped(&machine)?;
                self.store.remove(id)?;
                Ok(Reply::Done(
                    "Removed from library. Disk images and snapshots were preserved.".into(),
                ))
            }
            Request::Clone { id, name } => {
                let old = self.machine(id)?;
                self.ensure_user_owns(&old)?;
                self.runtime.stopped(&old)?;
                let mut cloned = old.clone();
                cloned.id = Uuid::new_v4();
                cloned.name = name;
                cloned.owner_uid = Some(current_uid());
                cloned.file_transfers = false;
                cloned.usb_devices.clear();
                cloned.validate()?;
                let directory = self.directory(&cloned);
                fs::create_dir(&directory)?;
                let result: Result<()> = (|| {
                    for (index, disk) in cloned
                        .disks
                        .iter_mut()
                        .chain(&mut cloned.floppies)
                        .enumerate()
                    {
                        let destination = directory.join(format!("disk-{index}.qcow2"));
                        storage::image_command(
                            &self.image_tool(),
                            &["convert", "-f", &disk.format, "-O", "qcow2"],
                            &[&disk.path, &destination],
                        )?;
                        disk.path = destination;
                        disk.format = "qcow2".into();
                    }
                    copy_state(&self.directory(&old), &directory)?;
                    self.store.save(cloned)?;
                    Ok(())
                })();

                if result.is_err() {
                    let _ = fs::remove_dir_all(directory);
                }
                result?;
                Ok(Reply::Done(
                    "Independent clone created with a new VM identity and network address.".into(),
                ))
            }
            Request::Snapshots(id) => {
                let directory = self.directory(&self.machine(id)?).join("snapshots");
                let mut names = Vec::new();

                if directory.exists() {
                    for entry in fs::read_dir(directory)? {
                        let entry = entry?;

                        if entry.path().join("machine.json").is_file() {
                            names.push(entry.file_name().to_string_lossy().into_owned());
                        }
                    }
                }
                names.sort();
                Ok(Reply::Text(if names.is_empty() {
                    "No snapshots yet.".into()
                } else {
                    names.join("\n")
                }))
            }
            Request::Snapshot {
                id,
                name,
                operation,
            } => {
                self.ensure_user_owns(&self.machine(id)?)?;
                self.snapshot(id, &name, &operation)?;
                Ok(Reply::Done(format!("Snapshot {operation} completed.")))
            }
            Request::Console(id) => {
                let machine = self.machine(id)?;
                self.ensure_user_owns(&machine)?;
                ensure!(
                    self.runtime.alive(&machine)?,
                    "Start the VM to open its console."
                );
                if self.runtime.has_accelerated_console(&machine)? {
                    Ok(Reply::AcceleratedConsole(
                        self.runtime.viewer_socket(&machine),
                    ))
                } else {
                    Ok(Reply::Console(self.runtime.socket(&machine, "vnc")))
                }
            }
            Request::Monitor {
                id,
                command,
                arguments,
            } => {
                ensure!(!command.is_empty(), "Enter a QMP command");
                let machine = self.machine(id)?;
                self.ensure_user_owns(&machine)?;
                let response = self
                    .runtime
                    .qmp(&machine)?
                    .execute(&command, arguments)?;
                Ok(Reply::Text(serde_json::to_string_pretty(&response)?))
            }
            Request::Logs(id) => {
                let machine = self.machine(id)?;
                let directory = self.directory(&machine);
                let mut sections = Vec::new();
                if machine.hyperv {
                    sections.push(self.hyperv_readiness(&machine));
                }
                for name in ["qemu.log", "qemu.previous.log", "serial.log", "tpm.log"] {
                    if let Ok(content) = fs::read_to_string(directory.join(name)) {
                        sections.push(format!("{name}\n{content}"));
                    }
                }
                let text = sections.join("\n\n");
                Ok(Reply::Text(if text.is_empty() {
                    "No activity log yet. Start the VM first.".into()
                } else {
                    text
                }))
            }
            Request::OpenMachine(path) => Ok(Reply::OpenedMachine(storage::open_machine(
                &self.image_tool(),
                &path,
            )?)),
            Request::InspectDisk(path) => Ok(Reply::Text(serde_json::to_string_pretty(
                &storage::inspect(&self.image_tool(), &path)?,
            )?)),
        }
    }

    /// Build a compact host + optional live guest Hyper-V readiness summary for Activity logs.
    fn hyperv_readiness(&self, machine: &Machine) -> String {
        let running = self.runtime.alive(machine).unwrap_or(false);
        let guest_probe = if !running {
            "VM stopped".to_owned()
        } else if !machine.guest_agent {
            "guest agent disabled".to_owned()
        } else {
            self.probe_guest_hyperv(machine)
                .unwrap_or_else(|error| format!("guest agent unavailable ({error})"))
        };
        format_hyperv_readiness(
            machine.kvm,
            machine.hyperv,
            crate::runtime::nested_kvm_enabled(),
            &guest_probe,
        )
    }

    fn probe_guest_hyperv(&self, machine: &Machine) -> Result<String> {
        let socket = self.runtime.socket(machine, "qga");
        let mut qga = crate::qga::Qga::connect_with_timeout(&socket, Duration::from_secs(2))?;
        let script = concat!(
            "$hv = (Get-CimInstance Win32_ComputerSystem -ErrorAction SilentlyContinue).HypervisorPresent; ",
            "$bcd = (bcdedit /enum '{current}' 2>$null | Select-String 'hypervisorlaunchtype|testsigning' | ForEach-Object { $_.Line.Trim() }) -join '; '; ",
            "$hvci = (Get-ItemProperty -Path 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\DeviceGuard\\Scenarios\\HypervisorEnforcedCodeIntegrity' -Name Enabled -ErrorAction SilentlyContinue).Enabled; ",
            "Write-Output \"hypervisor_present=$hv | hvci=$(if ($hvci -eq 1) {'on'} else {'off'}) | $bcd\""
        );
        let result = qga.exec_with_timeout(
            "powershell.exe",
            &["-NoProfile".into(), "-Command".into(), script.into()],
            Duration::from_secs(4),
        )?;
        let line = String::from_utf8_lossy(&result.stdout).trim().to_owned();
        ensure!(!line.is_empty(), "empty response from guest");
        Ok(line)
    }

    fn spawn_usb_mount(&self, machine: &Machine, share: crate::runtime::sharing::GuestShare) {
        let socket = self.runtime.socket(machine, "qga");
        thread::spawn(move || {
            for attempt in 0..=10 {
                thread::sleep(Duration::from_secs(3));
                if !share.running() {
                    return;
                }
                let Ok(mut qga) = crate::qga::Qga::connect_with_timeout(&socket, Duration::from_secs(2)) else {
                    continue;
                };
                match qga.mount_usb_share(&share) {
                    Ok(_) => return,
                    Err(_) if attempt < 10 => continue,
                    Err(err) => eprintln!("USB share setup: {err}"),
                }
            }
        });
    }

    fn owned_machines(&self) -> Vec<Machine> {
        self.store.catalog.machines.iter()
            .filter(|machine| self.runtime.owns(machine.id))
            .cloned().collect()
    }

    fn request_power(&self, machine: &Machine, force: bool) -> Result<()> {
        let shutdown = (|| -> Result<()> {
            let mut qmp = self.runtime.qmp(machine)?;
            ensure!(
                qmp.execute("query-uuid", json!({}))?["UUID"] == machine.id.to_string(),
                "VM identity mismatch"
            );
            if force {
                qmp.power_off()?;
            } else {
                match qmp.execute("query-status", json!({}))?["status"].as_str() {
                    Some("shutdown") => return Ok(()),
                    Some("paused") => {
                        qmp.execute("cont", json!({}))?;
                    }
                    _ => {}
                }
                qmp.execute("system_powerdown", json!({}))?;
            }
            Ok(())
        })();
        // QMP can disappear just before the guest process exits. Wait for
        // the process below instead of reporting a failed graceful shutdown.
        if let Err(error) = shutdown {
            if force || !is_qmp_disconnect(&error) {
                return Err(error);
            }
        }
        Ok(())
    }

    /// Never let the desktop disappear until its guests have stopped and owned helpers exited.
    /// A normal shutdown timeout leaves the workspace open; force requires a separate UI choice.
    /// When `owned_only` is true, VMs launched by other manager sessions are left untouched.
    fn close_workspace(&mut self, force: bool, owned_only: bool) -> Result<Reply> {
        let machines = if owned_only {
            self.owned_machines()
        } else {
            self.store.catalog.machines.clone()
        };
        for machine in &machines {
            if self.runtime.alive(machine)? {
                self.request_power(machine, force)?;
            }
        }
        let deadline = Instant::now()
            + if force {
                STOP_TIMEOUT
            } else {
                SHUTDOWN_TIMEOUT
            };

        loop {
            let mut remaining = Vec::new();

            for machine in &machines {
                if self.runtime.alive(machine)? {
                    remaining.push(machine.name.clone());
                }
            }
            if remaining.is_empty() {
                self.runtime.reap_children();
                return Ok(Reply::Closed);
            }
            ensure!(
                !force || Instant::now() < deadline,
                "QEMU has not exited yet"
            );
            ensure!(
                Instant::now() < deadline,
                "{CLOSE_BLOCKED}: {}",
                remaining.join(", ")
            );
            thread::sleep(STOP_POLL);
        }
    }

    /// Offline snapshots copy complete disks and firmware/TPM state. This also
    /// supports raw images and the unmigratable Lightning device without pretending
    /// to capture RAM. A complete manifest is published only after every copy succeeds.
    fn snapshot(&mut self, id: Uuid, name: &str, operation: &str) -> Result<()> {
        snapshot_name(name)?;
        let machine = self.machine(id)?;
        self.runtime.stopped(&machine)?;
        let directory = self.directory(&machine);
        let snapshots = directory.join("snapshots");
        fs::create_dir_all(&snapshots)?;
        let destination = snapshots.join(name);

        match operation {
            "create" => {
                ensure!(
                    !destination.exists(),
                    "A snapshot with this name already exists"
                );
                ensure!(
                    !(machine.disks.is_empty() && machine.floppies.is_empty()),
                    "Attach a disk before taking a snapshot"
                );
                let staging = tempfile::tempdir_in(&snapshots)?;

                for (index, disk) in machine.disks.iter().chain(&machine.floppies).enumerate() {
                    storage::image_command(
                        &self.image_tool(),
                        &["convert", "-f", &disk.format, "-O", "qcow2"],
                        &[
                            &disk.path,
                            &staging.path().join(format!("disk-{index}.qcow2")),
                        ],
                    )?;
                }
                copy_state(&directory, staging.path())?;
                fs::write(
                    staging.path().join("machine.json"),
                    serde_json::to_vec_pretty(&machine)?,
                )?;
                fs::rename(staging.path(), destination)?;
            }
            "restore" => {
                let mut restored: Machine =
                    serde_json::from_slice(&fs::read(destination.join("machine.json"))?)?;
                ensure!(restored.id == id, "Snapshot belongs to another VM");
                // Restore into new files, then switch the catalog. Original disks remain intact.
                let restore_dir = directory.join(format!("restore-{}", Uuid::new_v4()));
                fs::create_dir(&restore_dir)?;
                for (index, disk) in restored
                    .disks
                    .iter_mut()
                    .chain(&mut restored.floppies)
                    .enumerate()
                {
                    let path = restore_dir.join(format!("disk-{index}.qcow2"));
                    storage::image_command(
                        &self.image_tool(),
                        &["convert", "-f", "qcow2", "-O", "qcow2"],
                        &[&destination.join(format!("disk-{index}.qcow2")), &path],
                    )?;
                    disk.path = path;
                    disk.format = "qcow2".into();
                }
                // Preserve the previous firmware state before replacing it.
                let backup = directory.join(format!("state-before-{}", Uuid::new_v4()));
                fs::create_dir(&backup)?;
                copy_state(&directory, &backup)?;
                copy_state(&destination, &directory)?;
                if let Err(error) = self.store.save(restored) {
                    copy_state(&backup, &directory)?;
                    return Err(error);
                }
            }
            "delete" => {
                ensure!(
                    destination.join("machine.json").is_file(),
                    "Snapshot does not exist"
                );
                fs::remove_dir_all(destination)?;
            }
            _ => bail!("Unknown snapshot operation"),
        }
        Ok(())
    }
}

fn format_hyperv_readiness(
    kvm: bool,
    hyperv: bool,
    nested_kvm: Option<bool>,
    guest_probe: &str,
) -> String {
    let cpu = match (kvm, hyperv) {
        (true, true) => "enabled (-cpu host,hv-passthrough)",
        (true, false) => "disabled (-cpu host)",
        (false, _) => "unavailable (KVM disabled)",
    };
    let nested = match nested_kvm {
        Some(true) => "enabled",
        Some(false) => "disabled (set kvm_amd.nested=1 or kvm_intel.nested=1 on host)",
        None => "unknown",
    };
    format!(
        "hyperv-readiness\nHyper-V enlightenments: {cpu}\nHost nested KVM: {nested}\nGuest status: {guest_probe}"
    )
}

fn copy_state(source: &Path, destination: &Path) -> Result<()> {
    for name in ["uefi-vars.fd", "secure-vars.fd"] {
        if source.join(name).is_file() {
            fs::copy(source.join(name), destination.join(name))?;
        }
    }
    if source.join("tpm").is_dir() {
        fs::create_dir_all(destination.join("tpm"))?;
        for entry in fs::read_dir(source.join("tpm"))? {
            let entry = entry?;

            if entry.file_type()?.is_file() {
                fs::copy(
                    entry.path(),
                    destination.join("tpm").join(entry.file_name()),
                )?;
            }
        }
    }
    Ok(())
}

pub fn binaries() -> Result<PathBuf> {
    let executable = std::env::current_exe()?;
    executable
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .context("Cannot locate BInaries")
}

/// Run exactly the SSH executable, with a quoted remote command and key-based auth.
/// Remote hosts run this same Rust backend through its line-delimited agent protocol.
pub fn ssh_command(host: &str, executable: &str, directory: &str) -> Result<Command> {
    ensure!(
        !host.is_empty()
            && !host.starts_with('-')
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "@._-:".contains(c)),
        "Invalid SSH host"
    );
    let quote = |value: &str| format!("'{}'", value.replace('\'', "'\\''"));
    let mut command = Command::new("ssh");
    command.args(["-T", "-oBatchMode=yes", "-oConnectTimeout=10", host]);
    command.arg(format!(
        "{} --agent --data-dir {}",
        quote(executable),
        quote(directory)
    ));
    Ok(command)
}

/// Recheck enumeration immediately before capture to avoid selecting a replacement
/// device at a recycled USB address. Opening the node does not claim an interface.
fn validate_usb_access(device: &UsbDevice) -> Result<()> {
    crate::usb::check(&crate::usb::scan()?, device)?;
    let node = format!("/dev/bus/usb/{:03}/{:03}", device.bus, device.address);
    fs::OpenOptions::new().read(true).write(true).open(&node)
        .with_context(|| format!("USB access denied for {node}. Reinstall the qemu-lightning package (udev rule 60-qemu-lightning-usb.rules) or grant your account access to this device, then retry"))?;
    Ok(())
}

fn is_addr_in_use(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::AddrInUse)
    })
}

fn is_qmp_disconnect(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause.downcast_ref::<std::io::Error>().is_some_and(|io| {
            matches!(
                io.kind(),
                std::io::ErrorKind::ConnectionRefused
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::UnexpectedEof
                    | std::io::ErrorKind::NotFound
                    | std::io::ErrorKind::NotConnected
            )
        }) || cause.to_string().contains("QMP disconnected")
    })
}

#[cfg(test)]
mod hyperv_tests {
    use super::*;

    #[test]
    fn readiness_report_covers_host_and_guest_states() {
        let on = format_hyperv_readiness(true, true, Some(true), "hypervisor_present=True | hvci=off");
        assert!(on.contains("enabled (-cpu host,hv-passthrough)"));
        assert!(on.contains("Host nested KVM: enabled"));
        assert!(on.contains("hypervisor_present=True | hvci=off"));

        let no_nested = format_hyperv_readiness(true, true, Some(false), "VM stopped");
        assert!(no_nested.contains("Host nested KVM: disabled"));
        assert!(no_nested.contains("Guest status: VM stopped"));

        let no_kvm = format_hyperv_readiness(false, false, None, "VM stopped");
        assert!(no_kvm.contains("unavailable (KVM disabled)"));
    }

    #[test]
    fn clipboard_sharing_defaults_on_and_toggles_live() {
        let dir = tempfile::tempdir().unwrap();
        let mut backend = Backend::new(dir.path(), dir.path().to_path_buf()).unwrap();
        let machine = Machine::new("Clipboard VM".into());
        assert!(machine.clipboard_sharing);
        let id = machine.id;
        backend.store.save(machine).unwrap();

        let Reply::Machines(views) = backend
            .handle(Request::SetClipboardSharing { id, enabled: false })
            .unwrap()
        else {
            panic!("expected machine list");
        };
        assert!(!views[0].machine.clipboard_sharing);

        let Reply::Machines(views) = backend
            .handle(Request::SetClipboardSharing { id, enabled: true })
            .unwrap()
        else {
            panic!("expected machine list");
        };
        assert!(views[0].machine.clipboard_sharing);
    }

    #[test]
    fn qmp_disconnect_distinguishes_exit_from_timeout() {
        let refused = anyhow::Error::new(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            "refused",
        ))
        .context("Could not connect to the VM control socket");
        assert!(is_qmp_disconnect(&refused));
        assert!(is_qmp_disconnect(&anyhow::anyhow!(
            "QMP disconnected or exceeded the message limit"
        )));

        let timed_out = anyhow::Error::new(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "timed out",
        ));
        assert!(!is_qmp_disconnect(&timed_out));
    }

    #[test]
    fn transfer_session_reservation_is_per_vm_and_released_after_failure() {
        let dir = tempfile::tempdir().unwrap();
        let mut first = Backend::new(dir.path(), dir.path().into()).unwrap();
        let mut second = Backend::new(dir.path(), dir.path().into()).unwrap();
        let machine = Machine::new("One".into());
        let other = Machine::new("Two".into());
        let lock = first.reserve_vm(&machine).unwrap();
        let independent = second.reserve_vm(&other).unwrap();
        drop(independent);
        let released = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            drop(lock);
        });
        let next = second.reserve_vm(&machine).unwrap();
        released.join().unwrap();
        drop(next);
        let mut offline = machine.clone();
        offline.firmware = Firmware::Bios;
        offline.network = Network::None;
        offline.tpm = false;
        first.store.save(offline).unwrap();
        // Only an offline VM launches QEMU; an already-running VM connects without error.
        for backend in [&mut first, &mut second] {
            let error = backend.handle(Request::Action {
                id: machine.id, action: Action::Start,
            }).err().expect("no emulator in temporary directory");
            assert_eq!(error.downcast_ref::<std::io::Error>().unwrap().kind(), std::io::ErrorKind::NotFound);
        }
    }

    #[test]
    fn reconnected_manager_builds_tools_cd_without_starting_a_second_bridge() {
        let dir = tempfile::tempdir().unwrap();
        let mut backend = Backend::new(dir.path(), dir.path().into()).unwrap();
        let mut vm = Machine::new("Reconnected".into());
        vm.network = Network::Nat { forwards: vec![] };
        vm.file_transfers = true;
        backend.store.save(vm.clone()).unwrap();
        let root = backend.directory(&vm).join("transfers");
        let tools = dir.path().join("share/qemu-lightning");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&tools).unwrap();
        let saved = r#"{"port":23456,"token":"0123456789abcdef0123456789abcdef"}"#;
        fs::write(root.join("connection.json"), saved).unwrap();
        fs::write(tools.join("QemuTransfers.exe"), b"helper").unwrap();
        fs::write(tools.join("QemuGuestSetup.exe"), b"setup").unwrap();
        backend.prepare_transfer_cd(&vm, None, true).unwrap();
        let conf = root.join("extracted.conf");
        assert!(Command::new("xorriso").args(["-osirrox", "on", "-indev"])
            .arg(root.join("helper.iso")).args(["-extract", "/transfer.conf"])
            .arg(&conf).output().unwrap().status.success());
        assert_eq!(fs::read_to_string(conf).unwrap(),
            "10.0.2.2:23456\n0123456789abcdef0123456789abcdef\n");
        assert_eq!(fs::read_to_string(root.join("connection.json")).unwrap(), saved);
        assert!(backend.bridges.is_empty());
        let Reply::Done(result) = backend.handle(Request::SetupTransfers(vm.id)).unwrap()
            else { panic!("missing installation notice") };
        assert!(result.starts_with("Guest setup CD ready for startup"));
    }

    #[test]
    fn transfer_bridge_returns_to_another_window_after_failed_start() {
        let dir = tempfile::tempdir().unwrap();
        let mut first = Backend::new(dir.path(), dir.path().into()).unwrap();
        let mut second = Backend::new(dir.path(), dir.path().into()).unwrap();
        let mut vm = Machine::new("Missing tools".into());
        vm.network = Network::Nat { forwards: vec![] };
        vm.file_transfers = true;
        first.store.save(vm.clone()).unwrap();
        let bridge = first.start_bridge(&vm).unwrap();
        let config = bridge.configuration();
        assert!(second.start_bridge(&vm).is_err());
        drop(bridge);
        let error = first.handle(Request::Action {
            id: vm.id, action: Action::Start,
        }).err().unwrap();
        assert!(error.to_string().contains("Build the Windows transfer helper"), "{error}");
        assert_eq!(second.start_bridge(&vm).unwrap().configuration(), config);
    }

    #[test]
    fn multiple_backend_sessions_share_library_without_claiming_offline_transfers() {
        let dir = tempfile::tempdir().unwrap();
        let mut first = Backend::new(dir.path(), dir.path().to_path_buf()).unwrap();
        let mut second = Backend::new(dir.path(), dir.path().to_path_buf()).unwrap();

        let mut machine = Machine::new("Shared VM".into());
        machine.file_transfers = true;
        let id = machine.id;
        first.store.save(machine.clone()).unwrap();

        // Second session sees the newly created VM immediately on Request::List.
        let Reply::Machines(views) = second.handle(Request::List).unwrap() else {
            panic!("expected machine list");
        };
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].machine.id, id);
        assert!(!views[0].owned);

        // A stopped guest has no owner. Status, queueing, and a delayed
        // application poll from the previous run must never open a port.
        let path = dir.path().join("queued.txt");
        fs::write(&path, b"offline").unwrap();
        first.handle(Request::SendFiles { id, paths: vec![path] }).unwrap();
        assert!(first.handle(Request::Applications {
            id, change: None, inputs: Vec::new(),
        }).is_err());
        assert!(matches!(
            second.handle(Request::Transfers(id)).unwrap(),
            Reply::Transfers {
                managed_elsewhere: false,
                connected: false,
                queued: 1,
                ..
            }
        ));
        assert!(!first.directory(&machine).join("transfers/connection.json").exists());
        assert!(first.bridges.is_empty() && second.bridges.is_empty());
        assert!(matches!(
            second
                .handle(Request::CloseWorkspace { force: true })
                .unwrap(),
            Reply::Closed
        ));
    }

    #[test]
    fn backend_marks_and_enforces_per_user_vm_ownership() {
        let dir = tempfile::tempdir().unwrap();
        let mut backend = Backend::new(dir.path(), dir.path().to_path_buf()).unwrap();

        let mine = Machine::new("My VM".into());
        let my_id = mine.id;
        let mut foreign = Machine::new("Other User VM".into());
        foreign.owner_uid = Some(current_uid().wrapping_add(1));
        let foreign_id = foreign.id;

        backend.store.save(mine).unwrap();
        backend.store.save(foreign).unwrap();

        let Reply::Machines(views) = backend.handle(Request::List).unwrap() else {
            panic!("expected machine list");
        };
        let my_view = views.iter().find(|v| v.machine.id == my_id).unwrap();
        let foreign_view = views.iter().find(|v| v.machine.id == foreign_id).unwrap();
        assert!(my_view.user_owned);
        assert!(!foreign_view.user_owned);

        for req in [
            Request::Action {
                id: foreign_id,
                action: Action::Start,
            },
            Request::Console(foreign_id),
            Request::Remove(foreign_id),
        ] {
            let err = backend.handle(req).unwrap_err();
            assert!(
                err.to_string().contains("belongs to another user"),
                "unexpected error: {err}"
            );
        }
    }
}
