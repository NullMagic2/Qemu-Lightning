//! Module: lightning.manager.model
//! Purpose: Define validated, versioned VM settings shared by UI and backend.
//! Created: 2026-10-08
//! Architecture: Plain data only; runtime compiles it to QEMU arguments.
use anyhow::{bail, ensure, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

pub const SCHEMA_VERSION: u32 = 1;
pub const MIB_PER_GIB: u32 = 1024;
pub const MIN_MEMORY_MIB: u32 = 128;
pub const MAX_MEMORY_MIB: u32 = 1048576;
pub const MAX_CPUS: u32 = 512;
pub const DEFAULT_MEMORY_MIB: u32 = 8192;
pub const DEFAULT_CPUS: u32 = 4;
pub const DEFAULT_DISK_GIB: u64 = 80;
pub const MAX_DISKS: usize = 16;
pub const MAX_OPTICAL_DRIVES: usize = 8;
pub const MAX_FLOPPY_DRIVES: usize = 2;
pub const DISK_IN_USE: &str = "A VM disk is already in use";
pub const LIBRARY_BUSY: &str = "The VM library is locked. If you recently updated Qemu Lightning, close any idle windows from the previous version on all desktops, then try again.";
pub const CLOSE_BLOCKED: &str = "Some VMs have not shut down";
pub const SHUTDOWN_BLOCKED: &str = "The VM did not respond to normal shutdown";
pub const SHUTDOWN_GRACE_SECONDS: u64 = 120;
pub const MAX_AUDIO_SOURCE_BYTES: usize = 256;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub enum DiskKind {
    #[default]
    Hdd,
    Ssd,
}
pub const MAX_USB_DEVICES: usize = 15;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Disk {
    #[serde(default)]
    pub kind: DiskKind,
    pub path: PathBuf,
    pub format: String,
    pub read_only: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Forward {
    pub host_port: u16,
    pub guest_port: u16,
    pub udp: bool,
    /// Listen on every host address instead of loopback only, so other LAN
    /// machines can reach the guest port. Off by default (DESIGN.md decision 7).
    #[serde(default)]
    pub lan: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct UsbDevice {
    pub vendor: u16,
    pub product: u16,
    pub bus: u8,
    pub address: u8,
    pub name: String,
    #[serde(default)]
    pub is_storage: bool,
    #[serde(default)]
    pub device_kind: String,
    #[serde(default)]
    pub capacity_bytes: Option<u64>,
    #[serde(default)]
    pub serial: Option<String>,
    #[serde(default)]
    pub mount_points: Vec<PathBuf>,
    #[serde(default)]
    pub block_devices: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum UsbStorageMode {
    #[default]
    HostOnly,
    SharedSmb,
    GuestOnly,
}

pub fn usb_id(device: &UsbDevice) -> String {
    format!("usb_{}_{}", device.bus, device.address)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum Network {
    Nat { forwards: Vec<Forward> },
    Bridge { name: String },
    Isolated,
    None,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum Firmware {
    Bios,
    Uefi,
    WindowsSecure,
}

/// Playback preferences of one VM. The microphone fields stay at the root
/// for compatibility with older catalogs and remain explicitly opt-in.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum SoundCard {
    #[default]
    Hda,
    Ac97,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum AudioDriver {
    #[default]
    Auto,
    Pulse,
    Alsa,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AudioSettings {
    pub output: bool,
    pub sink: String,
    pub volume: u8,
    pub card: SoundCard,
    pub driver: AudioDriver,
    pub rate: u32,
    pub channels: u8,
    pub buffer_ms: u32,
    pub latency_ms: u32,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            output: true,
            sink: String::new(),
            volume: 100,
            card: SoundCard::Hda,
            driver: AudioDriver::Auto,
            rate: 48_000,
            channels: 2,
            buffer_ms: 100,
            latency_ms: 80,
        }
    }
}

impl AudioSettings {
    pub fn gain_percent(&self) -> u8 {
        if self.output { self.volume } else { 0 }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.volume <= 100, "VM volume must be between 0 and 100.");
        ensure!(matches!(self.rate, 44_100 | 48_000 | 96_000), "Unsupported audio sample rate.");
        ensure!(matches!(self.channels, 1 | 2), "Choose mono or stereo.");
        ensure!(matches!(self.buffer_ms, 25 | 50 | 100 | 200)
            && matches!(self.latency_ms, 10 | 20 | 40 | 80 | 160)
            && self.latency_ms <= self.buffer_ms, "Invalid audio buffer or latency.");
        ensure!(self.sink.len() <= MAX_AUDIO_SOURCE_BYTES
            && !self.sink.chars().any(char::is_control), "Invalid audio output device.");
        Ok(())
    }
}

/// Apply one control at a time to the latest definition on the worker.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum AudioChange {
    Output(bool),
    Sink(String),
    Volume(u8),
    Microphone(bool),
    Source(String),
    Card(SoundCard),
    Driver(AudioDriver),
    Rate(u32),
    Channels(u8),
    Buffer(u32),
    Latency(u32),
}

impl AudioChange {
    pub fn apply(self, m: &mut Machine) {
        match self {
            Self::Output(v) => m.audio.output = v,
            Self::Sink(v) => m.audio.sink = v,
            Self::Volume(v) => m.audio.volume = v,
            Self::Microphone(v) => m.microphone_passthrough = v,
            Self::Source(v) => m.microphone_source = v,
            Self::Card(v) => m.audio.card = v,
            Self::Driver(v) => m.audio.driver = v,
            Self::Rate(v) => m.audio.rate = v,
            Self::Channels(v) => m.audio.channels = v,
            Self::Buffer(v) => {
                m.audio.buffer_ms = v;
                if m.audio.latency_ms > v {
                    m.audio.latency_ms = v / 5 * 4;
                }
            }
            Self::Latency(v) => m.audio.latency_ms = v,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum ShareProtocol {
    #[default]
    Automatic,
    PrivateSmb,
    VirtioFs,
    NineP,
    WebDav,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ShareOptions {
    pub protocol: ShareProtocol,
    pub read_only: bool,
    pub auto_mount: bool,
}

impl Default for ShareOptions {
    fn default() -> Self {
        Self {
            protocol: ShareProtocol::Automatic,
            read_only: false,
            auto_mount: true,
        }
    }
}

/// Ordered by guest preference. Only the VM host probes its installed backends.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ShareChoices {
    pub available: Vec<ShareProtocol>,
    pub pending_start: bool,
}

impl ShareChoices {
    pub fn resolve(&self, options: ShareOptions) -> Option<ShareOptions> {
        let protocol = match options.protocol {
            ShareProtocol::Automatic => *self.available.first()?,
            p if self.available.contains(&p) => p,
            _ => return None,
        };
        Some(ShareOptions {
            protocol,
            ..options
        })
    }
}

impl Machine {
    // An address can be reused by a different drive after unplugging.
    fn storage_key(device: &UsbDevice) -> Option<String> {
        let serial = device.serial.as_deref()?.trim();
        (!serial.is_empty()).then(|| format!("{:04x}:{:04x}:{serial}", device.vendor, device.product))
    }

    pub fn remember_usb_options(&mut self, device: &UsbDevice, options: ShareOptions) {
        if let Some(key) = Self::storage_key(device) {
            if options == ShareOptions::default() {
                self.usb_preferences.remove(&key);
            } else {
                self.usb_preferences.insert(key, options);
            }
        }
    }

    pub fn usb_picker_options(&self, device: &UsbDevice, sharing: bool, available: &[ShareProtocol]) -> ShareOptions {
        // Opening the picker never changes a legacy 9p export or an active share.
        let mut choice = if sharing {
            self.usb_share
        } else {
            Self::storage_key(device).and_then(|key| self.usb_preferences.get(&key).copied())
        }.unwrap_or_default();
        if !available.contains(&choice.protocol) {
            choice.protocol = ShareProtocol::Automatic;
        }
        choice
    }

    pub fn share_options(&self) -> ShareOptions {
        // Older profiles always exported "shared" over 9p.
        self.usb_share.unwrap_or(ShareOptions {
            protocol: ShareProtocol::NineP,
            ..Default::default()
        })
    }

    pub fn windows_guest(&self) -> bool {
        let name = self.name.to_ascii_lowercase();
        self.firmware == Firmware::WindowsSecure
            || ["windows", "win10", "win11"]
                .iter()
                .any(|part| name.contains(part))
    }
}

/// UUID owns runtime identity; editable names never become paths or shell code.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Machine {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub cpus: u32,
    pub memory_mib: u32,
    pub kvm: bool,
    /// Expose Hyper-V enlightenments (`hv-passthrough`) for Windows and nested Hyper-V / WSL2.
    #[serde(default)]
    pub hyperv: bool,
    pub firmware: Firmware,
    pub tpm: bool,
    pub paravirtualized: bool,
    /// Omit the firmware VGA in the local accelerated window once the guest
    /// Lightning display driver is installed. Compatibility consoles keep VGA.
    #[serde(default)]
    pub single_lightning_display: bool,
    #[serde(default)]
    pub audio: AudioSettings,
    /// Host capture is opt-in; existing VM definitions remain playback-only.
    #[serde(default)]
    pub microphone_passthrough: bool,
    /// Empty follows the host default; otherwise selects a PulseAudio source.
    #[serde(default)]
    pub microphone_source: String,
    pub iso: Option<PathBuf>,
    pub disks: Vec<Disk>,
    #[serde(default)]
    pub optical: Vec<PathBuf>,
    #[serde(default)]
    pub floppies: Vec<Disk>,
    pub network: Network,
    #[serde(default = "enabled_by_default")]
    pub network_connected: bool,
    pub usb_devices: Vec<UsbDevice>,
    pub shared_folder: Option<PathBuf>,
    /// A removable share must still belong to the selected USB device at launch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_usb: Option<UsbDevice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usb_share: Option<ShareOptions>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub usb_preferences: std::collections::BTreeMap<String, ShareOptions>,
    #[serde(default)]
    pub file_transfers: bool,
    /// A user's explicit opt-out survives the next auto-attach on NAT.
    #[serde(default)]
    pub guest_tools_disabled: bool,
    /// Share copied text, formatting, and photos when the local display and guest tools are available.
    #[serde(default = "enabled_by_default")]
    pub clipboard_sharing: bool,
    /// Attach a local virtio-serial QEMU Guest Agent channel (org.qemu.guest_agent.0).
    #[serde(default)]
    pub guest_agent: bool,
    /// Selected generic package roots; dependencies resolve from the host catalog.
    #[serde(default)]
    pub guest_packages: Vec<String>,
    /// With NAT, restrict outbound traffic to the internet. Requires lightning-network.
    #[serde(default)]
    pub internet_only: bool,
    /// Host OS UID that owns this VM definition, when recorded.
    #[serde(default)]
    pub owner_uid: Option<u32>,
}

fn enabled_by_default() -> bool {
    true
}

pub fn current_uid() -> u32 {
    #[cfg(unix)]
    {
        // SAFETY: `geteuid` is thread-safe and has no preconditions.
        unsafe { libc::geteuid() }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

impl Machine {
    pub fn new(name: String) -> Self {
        Self {
            id: Uuid::new_v4(),
            name,
            description: String::new(),
            cpus: DEFAULT_CPUS,
            memory_mib: DEFAULT_MEMORY_MIB,
            kvm: true,
            hyperv: false,
            firmware: Firmware::Uefi,
            tpm: false,
            paravirtualized: false,
            single_lightning_display: false,
            audio: AudioSettings::default(),
            microphone_passthrough: false,
            microphone_source: String::new(),
            iso: None,
            disks: Vec::new(),
            optical: Vec::new(),
            floppies: Vec::new(),
            network_connected: true,
            network: Network::Nat {
                forwards: Vec::new(),
            },
            usb_devices: Vec::new(),
            shared_folder: None,
            shared_usb: None,
            usb_share: None,
            usb_preferences: Default::default(),
            file_transfers: false,
            guest_tools_disabled: false,
            clipboard_sharing: true,
            guest_agent: false,
            guest_packages: Vec::new(),
            internet_only: false,
            owner_uid: Some(current_uid()),
        }
    }

    /// Use one playback route. An explicit sink or microphone needs the
    /// host audio server even when the compatibility console is selected.
    pub fn console_audio(&self, accelerated: bool) -> bool {
        !accelerated && self.audio.driver == AudioDriver::Auto
            && self.audio.sink.is_empty() && !self.microphone_passthrough
    }

    pub fn attach_guest_tools(&self, available: bool) -> bool {
        !self.guest_tools_disabled && matches!(self.network, Network::Nat { .. })
            && (self.file_transfers || (self.guest_packages.is_empty() && available))
    }

    pub fn validate(&self) -> Result<()> {
        self.audio.validate()?;
        ensure!(
            self.microphone_source.len() <= MAX_AUDIO_SOURCE_BYTES
                && !self.microphone_source.chars().any(char::is_control),
            "Microphone source must be at most 256 bytes without control characters."
        );
        ensure!(
            !self.name.trim().is_empty() && !self.name.chars().any(char::is_control),
            "Enter a VM name without control characters."
        );
        ensure!(
            (1..=MAX_CPUS).contains(&self.cpus),
            "CPU count is outside the supported range."
        );
        ensure!(
            (MIN_MEMORY_MIB..=MAX_MEMORY_MIB).contains(&self.memory_mib),
            "Memory is outside the supported range."
        );
        ensure!(
            !self.hyperv || self.kvm,
            "Hyper-V requires hardware CPU acceleration (KVM)."
        );
        ensure!(
            self.usb_devices.len() <= MAX_USB_DEVICES,
            "Too many USB devices."
        );
        for (index, device) in self.usb_devices.iter().enumerate() {
            ensure!(
                device.bus > 0 && device.address > 0 && device.vendor > 0 && device.product > 0,
                "USB devices require an exact bus, address and vendor/product identity."
            );
            ensure!(
                !self.usb_devices[..index]
                    .iter()
                    .any(|old| usb_id(old) == usb_id(device)),
                "A USB device was selected twice."
            );
        }
        ensure!(
            self.guest_packages.len() <= lightning_guest_packages::MAX_PACKAGES
                && self
                    .guest_packages
                    .iter()
                    .all(|id| lightning_guest_packages::valid_package_id(id)),
            "Invalid guest package selection"
        );
        ensure!(self.disks.len() <= MAX_DISKS, "Too many disks.");
        ensure!(
            self.optical.len()
                + usize::from(self.iso.is_some())
                + usize::from(!self.guest_packages.is_empty())
                <= MAX_OPTICAL_DRIVES,
            "Too many CD/DVD drives."
        );
        ensure!(
            self.floppies.len() <= MAX_FLOPPY_DRIVES,
            "The floppy controller supports up to two drives."
        );
        for path in &self.optical {
            validate_path(path)?;
        }
        let mut attached = std::collections::HashSet::new();

        for disk in self.disks.iter().chain(&self.floppies) {
            let identity = disk
                .path
                .canonicalize()
                .unwrap_or_else(|_| disk.path.clone());
            ensure!(
                attached.insert(identity),
                "The same disk image cannot be attached twice."
            );
            ensure!(
                matches!(disk.format.as_str(), "raw" | "qcow2"),
                "Disk format must be raw or qcow2."
            );
            validate_path(&disk.path)?;
        }
        if let Some(path) = &self.iso {
            validate_path(path)?;
        }
        if let Some(path) = &self.shared_folder {
            validate_path(path)?;
        }
        match &self.network {
            Network::Bridge { name } => ensure!(
                !name.is_empty()
                    && name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c)),
                "Bridge names may contain letters, digits, underscores and hyphens."
            ),
            Network::Nat { forwards } => {
                for (index, port) in forwards.iter().enumerate() {
                    ensure!(
                        port.host_port > 0 && port.guest_port > 0,
                        "Forwarded ports must be nonzero."
                    );
                    ensure!(
                        !forwards[..index]
                            .iter()
                            .any(|p| p.host_port == port.host_port && p.udp == port.udp),
                        "Duplicate forwarded host port."
                    );
                }
            }
            _ => {}
        }
        Ok(())
    }
}

pub fn validate_path(path: &std::path::Path) -> Result<()> {
    ensure!(
        path.is_absolute(),
        "Use an absolute path: {}",
        path.display()
    );
    let text = path
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("Path must be UTF-8"))?;
    ensure!(
        !text.chars().any(char::is_control),
        "Paths cannot contain control characters."
    );
    Ok(())
}

pub fn snapshot_name(name: &str) -> Result<()> {
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-".contains(c))
    {
        bail!("Snapshot names may contain letters, digits, underscores and hyphens.");
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Catalog {
    pub version: u32,
    pub machines: Vec<Machine>,
}
impl Default for Catalog {
    fn default() -> Self {
        Self {
            version: SCHEMA_VERSION,
            machines: Vec::new(),
        }
    }
}

fn default_owned() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct View {
    /// Live mixer state, absent on stopped machines and older emulators.
    #[serde(default)]
    pub muted: Option<bool>,
    pub machine: Machine,
    pub state: String,
    pub details: String,
    /// True when this manager session launched the running VM (and owns its helper processes).
    #[serde(default = "default_owned")]
    pub owned: bool,
    /// True when the current OS user owns this VM.
    #[serde(default = "default_owned")]
    pub user_owned: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Action {
    Start,
    Pause,
    Resume,
    Shutdown,
    Reset,
    PowerOff,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Request {
    /// Stop workspace guests while keeping the management session available.
    PowerOffWorkspace,
    /// Send ACPI without blocking the UI worker. None targets only owned VMs.
    BeginShutdown(Option<Uuid>),
    CloseWorkspace {
        force: bool,
    },
    Applications {
        id: Uuid,
        change: Option<(String, bool)>,
        inputs: Vec<crate::apps::wire::Input>,
    },
    CaptureUsb {
        id: Uuid,
        device: UsbDevice,
        capture: bool,
    },
    SetUsbStorageMode {
        id: Uuid,
        device: UsbDevice,
        mode: UsbStorageMode,
        #[serde(default)]
        share: Option<ShareOptions>,
    },
    SetMuted { id: Uuid, muted: bool },
    SetNetwork {
        id: Uuid,
        connected: bool,
    },
    SetClipboardSharing {
        id: Uuid,
        enabled: bool,
    },
    SetupTransfers(Uuid),
    GuestPackages(Uuid),
    ListGuestPackages(Uuid),
    SetHardware { id: Uuid, setting: HardwareChange },
    PrepareGuestPackages {
        id: Uuid,
        selected: Vec<String>,
    },
    Transfers(Uuid),
    DropFiles {
        id: Uuid,
        #[serde(default)]
        window: Option<u64>,
        paths: Vec<PathBuf>,
        x: u64,
        y: u64,
    },
    SendFiles {
        id: Uuid,
        paths: Vec<PathBuf>,
    },
    UsbDevices(Uuid),
    List,
    Save(Machine),
    Create {
        machine: Machine,
        disk_gib: u64,
    },
    Action {
        id: Uuid,
        action: Action,
    },
    Remove(Uuid),
    Clone {
        id: Uuid,
        name: String,
    },
    Snapshots(Uuid),
    Snapshot {
        id: Uuid,
        name: String,
        operation: String,
    },
    Console(Uuid),
    Monitor {
        id: Uuid,
        command: String,
        arguments: serde_json::Value,
    },
    Logs(Uuid),
    InspectDisk(PathBuf),
    OpenMachine(PathBuf),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum HardwareChange {
    Audio(AudioChange),
    SingleDisplay(bool),
    Cpus(u32),
    Memory(u32),
    Virtio(bool),
    HyperV(bool),
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    GuestPackageChoices {
        id: Uuid,
        packages: Vec<lightning_guest_packages::Choice>,
        selected: Vec<String>,
    },
    GuestPackageNotice(String),
    Closed,
    OpenedMachine(Machine),
    Applications {
        id: Uuid,
        data: crate::apps::Snapshot,
        #[serde(skip)]
        live: crate::apps::Live,
    },
    Transfers {
        id: Uuid,
        enabled: bool,
        connected: bool,
        #[serde(default)]
        managed_elsewhere: bool,
        received: Vec<PathBuf>,
        queued: usize,
    },
    UsbDevices {
        #[serde(default)]
        sharing: ShareChoices,
        machine: Machine,
        devices: Vec<UsbDevice>,
        #[serde(default)]
        reserved: Vec<String>,
        running: bool,
    },
    Machines(Vec<View>),
    Text(String),
    Console(PathBuf),
    /// Socket of QEMU's Lightning display server.
    AcceleratedConsole(PathBuf),
    Done(String),
}
