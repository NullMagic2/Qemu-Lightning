//! USB enumeration, device classification, icon resolution, and safe storage unmounting
//! shared by the USB settings page, hotplug and VM startup.
//! Direct USB capture detaches the host driver. A captured keyboard cannot
//! deliver even the release shortcut to the manager.
use crate::model::{Machine, UsbDevice, UsbStorageMode};
use anyhow::{bail, ensure, Context, Result};
use std::{
    collections::BTreeSet,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    process::Command,
};

mod mount;
pub(crate) use mount::mount_for_sharing;

pub const UNKNOWN_ICON_PATH: &str = "generic/156-generic-usb-unknown.png";

#[derive(Clone, Debug)]
pub struct HostDevice {
    pub device: UsbDevice,
    pub reserved: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconResolution {
    pub path: &'static str,
    pub fallback_key: &'static str,
    pub exact: bool,
}

struct VerifiedIcon {
    vendor: u16,
    product: u16,
    alias: Option<&'static str>,
    path: &'static str,
    fallback_key: &'static str,
}

/// Verified USB vendor/product mappings to artwork in `usb-device-icons/`.
/// Only real, confirmed USB IDs belong here; uncertain models fall back to
/// their confirmed device type in `fallbacks.json` or `unknown` (156).
const VERIFIED_ICONS: &[VerifiedIcon] = &[
    // Shared identifiers need product evidence in addition to the USB ID.
    VerifiedIcon {
        vendor: 0x0781,
        product: 0x5567,
        alias: Some("sandisk 3.2gen1"),
        path: "icons/165-black-molded-flash-drive.png",
        fallback_key: "flash-drive",
    },
    VerifiedIcon {
        vendor: 0x174c,
        product: 0x55aa,
        alias: Some("samsung ssd 850 evo"),
        path: "icons/166-graphite-sata-ssd.png",
        fallback_key: "ssd",
    },
    VerifiedIcon {
        vendor: 0x07ca,
        product: 0xb865,
        alias: None,
        path: "icons/167-indigo-tv-tuner.png",
        fallback_key: "video-capture",
    },
    VerifiedIcon {
        vendor: 0x0db0,
        product: 0x0076,
        alias: Some("mystic light"),
        path: "icons/168-rgb-lighting-controller.png",
        fallback_key: "unknown",
    },
    VerifiedIcon {
        vendor: 0x056a,
        product: 0x00d4,
        alias: None,
        path: "icons/169-bamboo-pen-tablet.png",
        fallback_key: "pen-tablet",
    },
    // SanDisk flash drives
    VerifiedIcon {
        vendor: 0x0781,
        product: 0x5581,
        alias: None,
        path: "icons/002-black-slider-flash-drive.png",
        fallback_key: "flash-drive",
    },
    VerifiedIcon {
        vendor: 0x0781,
        product: 0x5591,
        alias: None,
        path: "icons/002-black-slider-flash-drive.png",
        fallback_key: "flash-drive",
    },
    VerifiedIcon {
        vendor: 0x0781,
        product: 0x5583,
        alias: None,
        path: "icons/004-nano-flash-drive.png",
        fallback_key: "flash-drive",
    },
    // Samsung Portable SSDs
    VerifiedIcon {
        vendor: 0x04e8,
        product: 0x4001,
        alias: None,
        path: "icons/014-blue-portable-ssd.png",
        fallback_key: "ssd",
    },
    VerifiedIcon {
        vendor: 0x04e8,
        product: 0x61f5,
        alias: None,
        path: "icons/013-silver-portable-ssd.png",
        fallback_key: "ssd",
    },
    // Xbox Wireless Controllers
    VerifiedIcon {
        vendor: 0x045e,
        product: 0x02ea,
        alias: None,
        path: "icons/025-black-wireless-gamepad.png",
        fallback_key: "controller",
    },
    VerifiedIcon {
        vendor: 0x045e,
        product: 0x02fd,
        alias: None,
        path: "icons/025-black-wireless-gamepad.png",
        fallback_key: "controller",
    },
    VerifiedIcon {
        vendor: 0x045e,
        product: 0x0b12,
        alias: None,
        path: "icons/025-black-wireless-gamepad.png",
        fallback_key: "controller",
    },
    VerifiedIcon {
        vendor: 0x045e,
        product: 0x0b13,
        alias: None,
        path: "icons/025-black-wireless-gamepad.png",
        fallback_key: "controller",
    },
    // Sony DualShock 4 / DualSense
    VerifiedIcon {
        vendor: 0x054c,
        product: 0x09cc,
        alias: None,
        path: "icons/026-white-gamepad.png",
        fallback_key: "controller",
    },
    VerifiedIcon {
        vendor: 0x054c,
        product: 0x0ce6,
        alias: None,
        path: "icons/026-white-gamepad.png",
        fallback_key: "controller",
    },
    // AVerMedia TV Tuners / Capture
    VerifiedIcon {
        vendor: 0x07ca,
        product: 0x0837,
        alias: None,
        path: "icons/060-coaxial-tv-tuner.png",
        fallback_key: "video-capture",
    },
    VerifiedIcon {
        vendor: 0x07ca,
        product: 0xa867,
        alias: None,
        path: "icons/060-coaxial-tv-tuner.png",
        fallback_key: "video-capture",
    },
    VerifiedIcon {
        vendor: 0x07ca,
        product: 0x0551,
        alias: None,
        path: "icons/060-coaxial-tv-tuner.png",
        fallback_key: "video-capture",
    },
    // Logitech C920 / C922 Webcams
    VerifiedIcon {
        vendor: 0x046d,
        product: 0x082d,
        alias: None,
        path: "icons/049-hd-webcam.png",
        fallback_key: "webcam",
    },
    VerifiedIcon {
        vendor: 0x046d,
        product: 0x085c,
        alias: None,
        path: "icons/049-hd-webcam.png",
        fallback_key: "webcam",
    },
    // Focusrite Scarlett Audio Interfaces
    VerifiedIcon {
        vendor: 0x1235,
        product: 0x8210,
        alias: None,
        path: "icons/045-audio-interface.png",
        fallback_key: "audio-interface",
    },
    VerifiedIcon {
        vendor: 0x1235,
        product: 0x8211,
        alias: None,
        path: "icons/045-audio-interface.png",
        fallback_key: "audio-interface",
    },
    // YubiKey 5 Security Keys
    VerifiedIcon {
        vendor: 0x1050,
        product: 0x0407,
        alias: None,
        path: "icons/084-security-key.png",
        fallback_key: "security-key",
    },
    VerifiedIcon {
        vendor: 0x1050,
        product: 0x0402,
        alias: None,
        path: "icons/084-security-key.png",
        fallback_key: "security-key",
    },
    // Wacom Intuos Pen Tablets
    VerifiedIcon {
        vendor: 0x056a,
        product: 0x0374,
        alias: None,
        path: "icons/069-pen-tablet.png",
        fallback_key: "pen-tablet",
    },
    VerifiedIcon {
        vendor: 0x056a,
        product: 0x0375,
        alias: None,
        path: "icons/069-pen-tablet.png",
        fallback_key: "pen-tablet",
    },
];

/// Map a confirmed device type key to its generic fallback path in `fallbacks.json`.
pub fn generic_fallback_path(kind: &str) -> Option<(&'static str, &'static str)> {
    match kind {
        "printer" => Some(("printer", "generic/133-generic-usb-printer.png")),
        "webcam" => Some(("webcam", "generic/134-generic-usb-webcam.png")),
        "controller" => Some(("controller", "generic/135-generic-usb-controller.png")),
        "flash-drive" => Some(("flash-drive", "generic/136-generic-usb-flash-drive.png")),
        "ssd" => Some(("ssd", "generic/137-generic-usb-ssd.png")),
        "hdd" => Some(("hdd", "generic/138-generic-usb-hdd.png")),
        "optical-drive" => Some(("optical-drive", "generic/139-generic-usb-optical-drive.png")),
        "card-reader" => Some(("card-reader", "generic/140-generic-usb-card-reader.png")),
        "keyboard" => Some(("keyboard", "generic/141-generic-usb-keyboard.png")),
        "mouse" => Some(("mouse", "generic/142-generic-usb-mouse.png")),
        "microphone" => Some(("microphone", "generic/143-generic-usb-microphone.png")),
        "headset" => Some(("headset", "generic/144-generic-usb-headset.png")),
        "speaker" => Some(("speaker", "generic/145-generic-usb-speaker.png")),
        "audio-interface" => Some((
            "audio-interface",
            "generic/146-generic-usb-audio-interface.png",
        )),
        "midi-keyboard" => Some(("midi-keyboard", "generic/147-generic-usb-midi-keyboard.png")),
        "joystick" => Some(("joystick", "generic/148-generic-usb-joystick.png")),
        "hub" => Some(("hub", "generic/149-generic-usb-hub.png")),
        "wifi-adapter" => Some(("wifi-adapter", "generic/150-generic-usb-wifi-adapter.png")),
        "bluetooth-adapter" => Some((
            "bluetooth-adapter",
            "generic/151-generic-usb-bluetooth-adapter.png",
        )),
        "ethernet-adapter" => Some((
            "ethernet-adapter",
            "generic/152-generic-usb-ethernet-adapter.png",
        )),
        "serial-adapter" => Some((
            "serial-adapter",
            "generic/153-generic-usb-serial-adapter.png",
        )),
        "security-key" => Some(("security-key", "generic/154-generic-usb-security-key.png")),
        "dock" => Some(("dock", "generic/155-generic-usb-dock.png")),
        "scanner" => Some(("scanner", "generic/157-generic-usb-scanner.png")),
        "barcode-scanner" => Some((
            "barcode-scanner",
            "generic/158-generic-usb-barcode-scanner.png",
        )),
        "camera" => Some(("camera", "generic/159-generic-usb-camera.png")),
        "video-capture" => Some(("video-capture", "generic/160-generic-usb-video-capture.png")),
        "smartphone" => Some(("smartphone", "generic/161-generic-usb-smartphone.png")),
        "tablet" => Some(("tablet", "generic/162-generic-usb-tablet.png")),
        "pen-tablet" => Some(("pen-tablet", "generic/163-generic-usb-pen-tablet.png")),
        "microcontroller" => Some((
            "microcontroller",
            "generic/164-generic-usb-microcontroller.png",
        )),
        _ => None,
    }
}

/// Resolve artwork in strict priority order:
/// 1. Verified `(vendor, product)` (+ optional alias) table.
/// 2. Confirmed `device_kind` in `fallbacks.json`.
/// 3. Fallback to `unknown` (`generic/156-generic-usb-unknown.png`).
pub fn resolve_icon(device: &UsbDevice) -> IconResolution {
    let lower_name = device.name.to_ascii_lowercase();
    for entry in VERIFIED_ICONS {
        if entry.vendor == device.vendor && entry.product == device.product {
            if let Some(alias) = entry.alias {
                if !lower_name.contains(alias) {
                    continue;
                }
            }
            return IconResolution {
                path: entry.path,
                fallback_key: entry.fallback_key,
                exact: true,
            };
        }
    }
    if let Some((key, path)) = generic_fallback_path(&device.device_kind) {
        return IconResolution {
            path,
            fallback_key: key,
            exact: false,
        };
    }
    IconResolution {
        path: UNKNOWN_ICON_PATH,
        fallback_key: "unknown",
        exact: false,
    }
}

/// Format drive capacity in standard decimal storage units (e.g. `64 GB`, `1 TB`).
pub fn format_capacity(bytes: u64) -> String {
    const TB: f64 = 1_000_000_000_000.0;
    const GB: f64 = 1_000_000_000.0;
    const MB: f64 = 1_000_000.0;
    let b = bytes as f64;
    if b >= TB {
        let v = b / TB;
        if (v - v.round()).abs() < 0.05 {
            format!("{} TB", v.round() as u64)
        } else {
            format!("{v:.1} TB")
        }
    } else if b >= GB {
        let v = b / GB;
        if (v - v.round()).abs() < 0.05 || v >= 10.0 {
            format!("{} GB", v.round() as u64)
        } else {
            format!("{v:.1} GB")
        }
    } else if b >= MB {
        format!("{} MB", (b / MB).round() as u64)
    } else {
        format!("{bytes} B")
    }
}

/// Determine the current storage mode for a USB storage device on a machine.
pub fn storage_mode_for(machine: &Machine, device: &UsbDevice) -> UsbStorageMode {
    if machine
        .usb_devices
        .iter()
        .any(|saved| same_device(saved, device))
    {
        return UsbStorageMode::GuestOnly;
    }
    if let Some(shared) = &machine.shared_folder {
        if machine.shared_usb.as_ref().is_none_or(|saved| same_device(saved, device))
            && device.mount_points.iter().any(|mp| mp == shared)
        {
            return UsbStorageMode::SharedSmb;
        }
    }
    UsbStorageMode::HostOnly
}

pub(crate) fn reconnect_target<'a>(saved: &UsbDevice, hosts: &'a [HostDevice]) -> Option<&'a UsbDevice> {
    saved.serial.as_ref().filter(|s| !s.is_empty())?;
    let mut matches = hosts.iter().filter(|h| {
        h.device.serial == saved.serial && same_device(saved, &h.device)
    });
    let live = matches.next()?;
    (matches.next().is_none() && !live.reserved && live.device.is_storage
        && live.device.mount_points.is_empty()).then_some(&live.device)
}

/// Compare two `UsbDevice` descriptors for identity.
/// When both carry non-empty serial numbers, match on `(vendor, product, serial)`
/// so two identical units remain distinct even across address changes.
pub fn same_device(a: &UsbDevice, b: &UsbDevice) -> bool {
    if a.vendor != b.vendor || a.product != b.product {
        return false;
    }
    match (
        a.serial.as_deref().filter(|s| !s.is_empty()),
        b.serial.as_deref().filter(|s| !s.is_empty()),
    ) {
        (Some(sa), Some(sb)) => sa == sb,
        _ => a.bus == b.bus && a.address == b.address,
    }
}

fn read(path: &Path, field: &str) -> Option<String> {
    Some(fs::read_to_string(path.join(field)).ok()?.trim().to_owned())
}

#[derive(Default)]
struct Input {
    interface: PathBuf,
    primary: bool,
    keyboard: bool,
    mouse: bool,
    tablet: bool,
}

fn inputs() -> Vec<Input> {
    let Ok(entries) = fs::read_dir("/sys/class/input") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !entry.file_name().to_str()?.starts_with("event") {
                return None;
            }
            let interface = path.canonicalize().ok()?;
            let dev = read(&path, "dev")?;
            let data = fs::read_to_string(format!("/run/udev/data/c{dev}")).ok()?;
            let keyboard = data.lines().any(|line| line == "E:ID_INPUT_KEYBOARD=1");
            let mouse = data.lines().any(|line| {
                matches!(
                    line,
                    "E:ID_INPUT_MOUSE=1"
                        | "E:ID_INPUT_TOUCHPAD=1"
                        | "E:ID_INPUT_POINTINGSTICK=1"
                        | "E:ID_INPUT_TRACKBALL=1"
                )
            });
            Some(Input {
                interface,
                primary: keyboard || mouse,
                keyboard,
                mouse,
                tablet: data.lines().any(|line| line == "E:ID_INPUT_TABLET=1"),
            })
        })
        .collect()
}

struct BlockEntry {
    name: String,
    canonical: PathBuf,
    is_partition: bool,
    sectors: Option<u64>,
    removable: Option<bool>,
    rotational: Option<bool>,
}

fn scan_blocks() -> Vec<BlockEntry> {
    let Ok(entries) = fs::read_dir("/sys/class/block") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_owned();
            let path = entry.path();
            let canonical = path.canonicalize().ok()?;
            let is_partition = path.join("partition").exists();
            let sectors = read(&path, "size").and_then(|s| s.parse::<u64>().ok());
            let removable = read(&path, "removable").map(|v| v == "1");
            let rotational = read(&path, "queue/rotational").map(|v| v == "1");
            Some(BlockEntry {
                name,
                canonical,
                is_partition,
                sectors,
                removable,
                rotational,
            })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MountEntry {
    pub source: PathBuf,
    pub target: PathBuf,
}

fn unescape_mount_field(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 3 < bytes.len() {
            if let (Some(d1), Some(d2), Some(d3)) = (
                (bytes[i + 1] as char).to_digit(8),
                (bytes[i + 2] as char).to_digit(8),
                (bytes[i + 3] as char).to_digit(8),
            ) {
                let code = (d1 * 64 + d2 * 8 + d3) as u8;
                out.push(code as char);
                i += 4;
                continue;
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

pub(crate) fn parse_proc_mounts(content: &str) -> Vec<MountEntry> {
    content
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let src = parts.next()?;
            let dst = parts.next()?;
            if !src.starts_with("/dev/") {
                return None;
            }
            Some(MountEntry {
                source: PathBuf::from(unescape_mount_field(src)),
                target: PathBuf::from(unescape_mount_field(dst)),
            })
        })
        .collect()
}

fn read_mounts() -> Vec<MountEntry> {
    fs::read_to_string("/proc/mounts")
        .map(|s| parse_proc_mounts(&s))
        .unwrap_or_default()
}

#[derive(Clone, Debug)]
struct InterfaceInfo {
    class: String,
    subclass: String,
    protocol: String,
}

fn read_interfaces(path: &Path) -> Vec<InterfaceInfo> {
    let Ok(entries) = fs::read_dir(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for child in entries.flatten() {
        let Some(name) = child.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !name.contains(':') {
            continue;
        }
        let iface = child.path();
        if let Some(class) = read(&iface, "bInterfaceClass") {
            out.push(InterfaceInfo {
                class,
                subclass: read(&iface, "bInterfaceSubClass").unwrap_or_default(),
                protocol: read(&iface, "bInterfaceProtocol").unwrap_or_default(),
            });
        }
    }
    out
}

// Inspect every interface of a composite device. Boot protocols also catch
// keyboards/mice before udev is ready. A pen tablet can advertise boot mouse
// compatibility, so exempt only the interface identified as a tablet.
fn reserved(path: &Path, inputs: &[Input]) -> Option<bool> {
    let path = path.canonicalize().ok()?;
    if inputs
        .iter()
        .any(|i| i.primary && i.interface.starts_with(&path))
    {
        return Some(true);
    }
    let expected: usize = read(&path, "bNumInterfaces")?.parse().ok()?;
    let mut found = 0;
    for child in fs::read_dir(&path).ok()? {
        let child = child.ok()?;
        if !child.file_name().to_str()?.contains(':') {
            continue;
        }
        let interface = child.path();
        found += 1;
        if read(&interface, "bInterfaceClass")? == "03" {
            let protocol = read(&interface, "bInterfaceProtocol")?;
            if protocol == "01"
                || (protocol == "02"
                    && !inputs
                        .iter()
                        .any(|i| i.tablet && i.interface.starts_with(&interface)))
            {
                return Some(true);
            }
        }
    }
    // Never grant access on a partial scan, e.g. during unplug.
    (found > 0 && found == expected).then_some(false)
}

fn classify_device_kind(
    name: &str,
    interfaces: &[InterfaceInfo],
    canonical: &Path,
    inputs: &[Input],
    blocks: &[&BlockEntry],
) -> String {
    let lower = name.to_ascii_lowercase();
    let has_class = |cls: &str| interfaces.iter().any(|i| i.class == cls);

    if has_class("08") {
        if blocks.iter().any(|b| b.name.starts_with("sr"))
            || interfaces
                .iter()
                .any(|i| i.class == "08" && matches!(i.subclass.as_str(), "02" | "05"))
        {
            return "optical-drive".into();
        }
        if lower.contains("card reader") || lower.contains("sd/mmc") || lower.contains("sd reader") {
            return "card-reader".into();
        }
        if lower.contains("ssd") || lower.contains("nvme") || lower.contains("extreme portable") {
            return "ssd".into();
        }
        let whole_disks: Vec<&&BlockEntry> = blocks.iter().filter(|b| !b.is_partition).collect();
        if whole_disks.iter().any(|b| b.removable == Some(true)) {
            return "flash-drive".into();
        }
        if whole_disks.iter().any(|b| b.rotational == Some(true)) {
            return "hdd".into();
        }
        if whole_disks.iter().any(|b| b.rotational == Some(false)) {
            return "ssd".into();
        }
        return "unknown".into();
    }

    if has_class("07") {
        return "printer".into();
    }
    if has_class("0e") {
        if lower.contains("tuner") || lower.contains("capture") || lower.contains("elgato") {
            return "video-capture".into();
        }
        return "webcam".into();
    }
    if has_class("01") {
        if lower.contains("microphone") || lower.contains(" mic") || lower.ends_with("mic") {
            return "microphone".into();
        }
        if lower.contains("headset") || lower.contains("headphone") {
            return "headset".into();
        }
        if lower.contains("speaker") {
            return "speaker".into();
        }
        if lower.contains("midi") {
            return "midi-keyboard".into();
        }
        return "audio-interface".into();
    }
    if has_class("06") {
        if lower.contains("scanner") {
            return "scanner".into();
        }
        return "camera".into();
    }
    if interfaces
        .iter()
        .any(|i| i.class == "e0" && i.subclass == "01" && i.protocol == "01")
    {
        return "bluetooth-adapter".into();
    }
    if has_class("02") || has_class("0a") {
        if lower.contains("ethernet") || lower.contains("lan") || lower.contains("gigabit") {
            return "ethernet-adapter".into();
        }
        if lower.contains("wi-fi") || lower.contains("wifi") || lower.contains("wlan") {
            return "wifi-adapter".into();
        }
        return "serial-adapter".into();
    }
    if has_class("03") {
        if inputs
            .iter()
            .any(|i| i.tablet && i.interface.starts_with(canonical))
            || lower.contains("wacom")
            || lower.contains("pen tablet")
        {
            return "pen-tablet".into();
        }
        if lower.contains("yubikey") || lower.contains("fido") || lower.contains("security key") {
            return "security-key".into();
        }
        if lower.contains("gamepad")
            || lower.contains("controller")
            || lower.contains("xbox")
            || lower.contains("dualshock")
            || lower.contains("dualsense")
        {
            return "controller".into();
        }
        if lower.contains("joystick") || lower.contains("flight stick") {
            return "joystick".into();
        }
        let has_kbd = inputs
            .iter()
            .any(|i| i.keyboard && i.interface.starts_with(canonical))
            || interfaces
                .iter()
                .any(|i| i.class == "03" && i.protocol == "01");
        let has_mouse = inputs
            .iter()
            .any(|i| i.mouse && i.interface.starts_with(canonical))
            || interfaces
                .iter()
                .any(|i| i.class == "03" && i.protocol == "02");
        if has_kbd {
            return "keyboard".into();
        }
        if has_mouse {
            return "mouse".into();
        }
    }
    if has_class("09") {
        return "hub".into();
    }
    // Vendor-specific or composite hints
    if lower.contains("xbox") || lower.contains("controller") || lower.contains("gamepad") {
        return "controller".into();
    }
    if lower.contains("tuner") || lower.contains("capture") {
        return "video-capture".into();
    }
    if lower.contains("bluetooth") {
        return "bluetooth-adapter".into();
    }
    if lower.contains("wi-fi") || lower.contains("wifi") || lower.contains("wireless") {
        return "wifi-adapter".into();
    }
    if lower.contains("ethernet") || lower.contains("lan") {
        return "ethernet-adapter".into();
    }
    if lower.contains("ftdi") || lower.contains("cp210") || lower.contains("ch340") {
        return "serial-adapter".into();
    }
    "unknown".into()
}

// This bridge reports its own product string. Use the underlying disk only
// when a single whole drive is present and both SCSI fields identify it.
fn bridge_drive_name(blocks: &[&BlockEntry]) -> Option<String> {
    let mut disks = blocks.iter().filter(|b| !b.is_partition);
    let disk = disks.next()?;
    if disks.next().is_some() {
        return None;
    }
    let vendor = read(&disk.canonical, "device/vendor")?;
    let model = read(&disk.canonical, "device/model")?;
    if !vendor.eq_ignore_ascii_case("Samsung")
        || !model.to_ascii_lowercase().starts_with("ssd 850 evo ")
    {
        return None;
    }
    Some(format!("{vendor} {model}"))
}

pub fn scan() -> Result<Vec<HostDevice>> {
    let inputs = inputs();
    let all_blocks = scan_blocks();
    let mounts = read_mounts();
    let mut devices = Vec::new();
    for entry in fs::read_dir("/sys/bus/usb/devices")? {
        let path = entry?.path();
        let (Some(vendor), Some(product), Some(bus), Some(address)) = (
            read(&path, "idVendor"),
            read(&path, "idProduct"),
            read(&path, "busnum"),
            read(&path, "devnum"),
        ) else {
            continue;
        };
        if read(&path, "bDeviceClass").as_deref() == Some("09") {
            continue;
        }
        let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
        let interfaces = read_interfaces(&path);
        let is_storage = interfaces.iter().any(|i| i.class == "08");
        let serial = read(&path, "serial").filter(|s| !s.is_empty());
        let name = read(&path, "product")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("USB {vendor}:{product}"));

        let matching_blocks: Vec<&BlockEntry> = all_blocks
            .iter()
            .filter(|b| b.canonical.starts_with(&canonical))
            .collect();

        let vendor = u16::from_str_radix(&vendor, 16)?;
        let product = u16::from_str_radix(&product, 16)?;
        let name = if (vendor, product) == (0x174c, 0x55aa) {
            bridge_drive_name(&matching_blocks).unwrap_or(name)
        } else {
            name
        };

        let capacity_bytes = matching_blocks
            .iter()
            .filter(|b| !b.is_partition)
            .filter_map(|b| b.sectors.and_then(|s| s.checked_mul(512)))
            .filter(|&bytes| bytes > 0)
            .max();

        let block_devices: Vec<String> = matching_blocks
            .iter()
            .map(|b| format!("/dev/{}", b.name))
            .collect();

        let mut mount_points = BTreeSet::new();
        for blk in &block_devices {
            let blk_path = Path::new(blk);
            let blk_canon = blk_path.canonicalize().ok();
            for m in &mounts {
                let matched = m.source == blk_path
                    || blk_canon
                        .as_ref()
                        .is_some_and(|c| m.source.canonicalize().ok().as_ref() == Some(c));
                if matched {
                    mount_points.insert(m.target.clone());
                }
            }
        }

        // The CTL-460 also advertises a boot mouse interface. Keep its own
        // tablet row even when udev metadata is missing. Reservation is unchanged.
        let device_kind = if (vendor, product) == (0x056a, 0x00d4) {
            "pen-tablet".into()
        } else {
            classify_device_kind(&name, &interfaces, &canonical, &inputs, &matching_blocks)
        };

        devices.push(HostDevice {
            device: UsbDevice {
                vendor,
                product,
                bus: bus.parse()?,
                address: address.parse()?,
                name,
                is_storage,
                device_kind,
                capacity_bytes,
                serial,
                mount_points: mount_points.into_iter().collect(),
                block_devices,
            },
            reserved: reserved(&path, &inputs).unwrap_or(true),
        });
    }
    Ok(devices)
}

/// Revalidate live device identity (`bus`, `address`, `vendor`, `product`, `serial` if present)
/// and reservation status before acting. Returns the verified live `HostDevice`.
pub fn check(devices: &[HostDevice], target: &UsbDevice) -> Result<HostDevice> {
    let host = devices
        .iter()
        .find(|h| h.device.bus == target.bus && h.device.address == target.address)
        .context("This USB device is disconnected. Reconnect it and reopen USB.")?;
    ensure!(
        host.device.vendor == target.vendor && host.device.product == target.product,
        "The USB device at this address changed. Reopen USB and select it again."
    );
    if let Some(expected_serial) = target.serial.as_deref().filter(|s| !s.is_empty()) {
        ensure!(
            host.device.serial.as_deref() == Some(expected_serial),
            "A different USB unit is now at this address. Refresh USB devices and select it again."
        );
    }
    ensure!(
        !host.reserved,
        "This device is reserved for host input. Click the VM display to use the virtual keyboard and pointer."
    );
    Ok(host.clone())
}

/// Reject system or protected host mount points so we never attempt to unmount
/// the host OS root, home, boot, or system filesystems.
pub fn is_protected_mount(path: &Path) -> bool {
    if !path.is_absolute() {
        return true;
    }
    if path == Path::new("/") {
        return true;
    }
    const PROTECTED_EXACT: &[&str] = &[
        "/boot",
        "/boot/efi",
        "/home",
        "/usr",
        "/var",
        "/etc",
        "/opt",
        "/nix",
        "/snap",
        "/sys",
        "/proc",
        "/dev",
        "/run",
        "/root",
    ];
    for exact in PROTECTED_EXACT {
        let p = Path::new(exact);
        if path == p {
            return true;
        }
    }
    // Reject anything nested under critical OS trees (except /run/media which is removable media).
    for prefix in ["/boot", "/usr", "/var", "/etc", "/sys", "/proc", "/dev", "/snap"] {
        if path.starts_with(prefix) {
            return true;
        }
    }
    false
}

/// Flush host writes and safely unmount every mounted volume belonging to a USB storage device.
/// Never force-unmounts (`-f` or `-l`); refuses busy or protected volumes cleanly.
pub fn unmount_storage_device(device: &UsbDevice) -> Result<()> {
    let mounts = read_mounts();
    let mut affected: Vec<(PathBuf, PathBuf)> = Vec::new();
    for blk in &device.block_devices {
        let blk_path = Path::new(blk);
        let blk_canon = blk_path.canonicalize().ok();
        for m in &mounts {
            let matched = m.source == blk_path
                || blk_canon
                    .as_ref()
                    .is_some_and(|c| m.source.canonicalize().ok().as_ref() == Some(c));
            if matched {
                ensure!(
                    !is_protected_mount(&m.target),
                    "Refusing to unmount protected host volume {}.",
                    m.target.display()
                );
                affected.push((m.source.clone(), m.target.clone()));
            }
        }
    }
    if affected.is_empty() {
        return Ok(());
    }

    // Flush dirty buffers before unmounting.
    #[cfg(unix)]
    unsafe {
        libc::sync();
    }

    for (source, target) in &affected {
        let udisks = Command::new("udisksctl")
            .args(["unmount", "-b"])
            .arg(source)
            .arg("--no-user-interaction")
            .output();
        match udisks {
            Ok(out) if out.status.success() => {}
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
                let detail = if !stderr.is_empty() { stderr } else { stdout };
                bail!(
                    "Could not safely unmount {} ({}). Close any files or apps using this drive and try again. {}",
                    target.display(),
                    source.display(),
                    detail
                );
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                let umount = Command::new("umount").arg(target).output().with_context(|| {
                    format!("Could not run umount for {}", target.display())
                })?;
                if !umount.status.success() {
                    let detail = String::from_utf8_lossy(&umount.stderr).trim().to_owned();
                    bail!(
                        "Could not safely unmount {}. Close any files or apps using this drive and try again. {}",
                        target.display(),
                        detail
                    );
                }
            }
            Err(err) => {
                return Err(err).with_context(|| {
                    format!("Failed to invoke udisksctl for {}", source.display())
                });
            }
        }
    }

    // Verify all affected mounts are actually gone.
    let after = read_mounts();
    for (source, target) in &affected {
        if after.iter().any(|m| &m.target == target || &m.source == source) {
            bail!(
                "Volume {} is still mounted after unmount request; refusing exclusive USB capture.",
                target.display()
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composite_devices_and_tablets() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap();
        fs::write(path.join("bNumInterfaces"), " 2\n").unwrap();
        let make = |name: &str, protocol: &str| {
            let interface = path.join(name);
            fs::create_dir_all(&interface).unwrap();
            fs::write(interface.join("bInterfaceClass"), "03").unwrap();
            fs::write(interface.join("bInterfaceProtocol"), protocol).unwrap();
            interface
        };
        let aux = make("1-3:1.0", "00");
        assert_eq!(reserved(&path, &[]), None);
        let pen = make("1-3:1.1", "00");
        assert_eq!(reserved(&path, &[]), Some(false));
        let input = Input {
            interface: aux.join("input/event1"),
            primary: true,
            keyboard: true,
            mouse: false,
            tablet: false,
        };
        assert_eq!(reserved(&path, &[input]), Some(true));
        make("1-3:1.1", "01");
        assert_eq!(reserved(&path, &[]), Some(true));
        make("1-3:1.1", "02");
        assert_eq!(reserved(&path, &[]), Some(true));
        let tablet = Input {
            interface: pen.join("input/event3"),
            primary: false,
            keyboard: false,
            mouse: false,
            tablet: true,
        };
        assert_eq!(reserved(&path, &[tablet]), Some(false));
    }

    #[test]
    fn saved_devices_require_a_live_unreserved_match() {
        let mut dev = UsbDevice {
            bus: 8,
            address: 2,
            vendor: 1008,
            product: 35146,
            name: String::new(),
            ..Default::default()
        };
        let mut host = [HostDevice {
            device: dev.clone(),
            reserved: true,
        }];
        assert!(check(&[], &dev).is_err());
        assert!(check(&host, &dev).is_err());
        host[0].reserved = false;
        assert!(check(&host, &dev).is_ok());
        dev.vendor += 1;
        assert!(check(&host, &dev).is_err());
    }

    #[test]
    fn identical_units_with_serials_and_address_reuse() {
        let unit_a = UsbDevice {
            vendor: 0x0781,
            product: 0x5581,
            bus: 2,
            address: 4,
            name: "SanDisk Ultra".into(),
            serial: Some("AAA111".into()),
            is_storage: true,
            device_kind: "flash-drive".into(),
            ..Default::default()
        };
        let unit_b = UsbDevice {
            bus: 2,
            address: 5,
            serial: Some("BBB222".into()),
            ..unit_a.clone()
        };
        assert!(!same_device(&unit_a, &unit_b));

        // Address 4 reused by unit B after unplugging unit A: check must reject unit_a!
        let reused_host = [HostDevice {
            device: UsbDevice {
                bus: 2,
                address: 4,
                ..unit_b.clone()
            },
            reserved: false,
        }];
        assert!(check(&reused_host, &unit_a).is_err());
        assert!(check(&reused_host, &UsbDevice { bus: 2, address: 4, ..unit_b }).is_ok());
    }

    #[test]
    fn icon_resolution_exact_generic_and_unknown() {
        let sandisk = UsbDevice {
            vendor: 0x0781,
            product: 0x5581,
            name: "SanDisk Ultra".into(),
            device_kind: "flash-drive".into(),
            ..Default::default()
        };
        let res = resolve_icon(&sandisk);
        assert!(res.exact);
        assert_eq!(res.path, "icons/002-black-slider-flash-drive.png");
        assert_eq!(res.fallback_key, "flash-drive");

        let generic_printer = UsbDevice {
            vendor: 0x9999,
            product: 0x0001,
            name: "Generic Printer".into(),
            device_kind: "printer".into(),
            ..Default::default()
        };
        let res2 = resolve_icon(&generic_printer);
        assert!(!res2.exact);
        assert_eq!(res2.path, "generic/133-generic-usb-printer.png");
        assert_eq!(res2.fallback_key, "printer");

        let unknown = UsbDevice {
            vendor: 0x9999,
            product: 0x0002,
            name: "Mystery Box".into(),
            device_kind: "unknown".into(),
            ..Default::default()
        };
        let res3 = resolve_icon(&unknown);
        assert!(!res3.exact);
        assert_eq!(res3.path, UNKNOWN_ICON_PATH);
        assert_eq!(res3.fallback_key, "unknown");
    }

    #[test]
    fn identified_device_art_and_shared_ids() {
        for (vendor, product, name, id) in [
            (0x0781, 0x5567, "SanDisk 3.2Gen1", "165"),
            (0x174c, 0x55aa, "Samsung SSD 850 EVO 1TB", "166"),
            (0x07ca, 0xb865, "AVerMedia A865R", "167"),
            (0x0db0, 0x0076, "MYSTIC LIGHT", "168"),
            (0x056a, 0x00d4, "CTL-460", "169"),
        ] {
            let device = UsbDevice {
                vendor,
                product,
                name: name.into(),
                ..Default::default()
            };
            let icon = resolve_icon(&device);
            assert!(icon.exact && icon.path.starts_with(&format!("icons/{id}-")));
        }
        for (vendor, product, name) in [
            (0x0781, 0x5567, "Cruzer Blade"),
            (0x174c, 0x55aa, "Best USB Device"),
            (0x174c, 0x55aa, "Samsung SSD 870 EVO 1TB"),
            (0x0db0, 0x0076, "Other HID"),
        ] {
            assert!(!resolve_icon(&UsbDevice {
                vendor,
                product,
                name: name.into(),
                ..Default::default()
            }).exact);
        }
    }

    #[test]
    fn bridge_requires_one_identified_whole_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("device");
        fs::create_dir(&path).unwrap();
        let disk = BlockEntry {
            canonical: dir.path().into(),
            name: "sda".into(),
            is_partition: false,
            sectors: None,
            removable: None,
            rotational: None,
        };
        assert!(bridge_drive_name(&[&disk]).is_none());
        fs::write(path.join("vendor"), "Samsung ").unwrap();
        fs::write(path.join("model"), "SSD 850 EVO 1TB ").unwrap();
        assert_eq!(bridge_drive_name(&[&disk]).as_deref(), Some("Samsung SSD 850 EVO 1TB"));
        assert!(bridge_drive_name(&[&disk, &disk]).is_none());
        fs::write(path.join("model"), "SSD 870 EVO 1TB").unwrap();
        assert!(bridge_drive_name(&[&disk]).is_none());
    }

    #[test]
    fn legacy_usb_device_json_deserializes_with_defaults() {
        let legacy = r#"{"vendor":1921,"product":21889,"bus":1,"address":3,"name":"SanDisk Ultra"}"#;
        let parsed: UsbDevice = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.vendor, 0x0781);
        assert_eq!(parsed.product, 0x5581);
        assert!(!parsed.is_storage);
        assert!(parsed.device_kind.is_empty());
        assert!(parsed.capacity_bytes.is_none());
        assert!(parsed.serial.is_none());
        assert!(parsed.mount_points.is_empty());
        assert!(parsed.block_devices.is_empty());
    }

    #[test]
    fn protected_mounts_and_proc_mounts_unescaping() {
        assert!(is_protected_mount(Path::new("/")));
        assert!(is_protected_mount(Path::new("/home")));
        assert!(is_protected_mount(Path::new("/boot/efi")));
        assert!(is_protected_mount(Path::new("/usr/local")));
        assert!(!is_protected_mount(Path::new("/media/x/My Drive")));
        assert!(!is_protected_mount(Path::new("/run/media/x/USB")));

        let parsed = parse_proc_mounts(
            "/dev/sdb1 /media/x/My\\040Drive vfat rw,nosuid 0 0\nproc /proc proc rw 0 0\n",
        );
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].source, PathBuf::from("/dev/sdb1"));
        assert_eq!(parsed[0].target, PathBuf::from("/media/x/My Drive"));
    }
}
