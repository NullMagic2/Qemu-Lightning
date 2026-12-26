//! USB enumeration shared by the settings page, hotplug and VM startup.
//! Direct USB capture detaches the host driver. A captured keyboard cannot
//! deliver even the release shortcut to the manager.
use crate::model::UsbDevice;
use anyhow::{ensure, Context, Result};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(crate) struct HostDevice {
    pub device: UsbDevice,
    pub reserved: bool,
}

fn read(path: &Path, field: &str) -> Option<String> {
    Some(fs::read_to_string(path.join(field)).ok()?.trim().to_owned())
}

#[derive(Default)]
struct Input {
    interface: PathBuf,
    primary: bool,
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
            Some(Input {
                interface,
                primary: data.lines().any(|line| {
                    matches!(
                        line,
                        "E:ID_INPUT_KEYBOARD=1"
                            | "E:ID_INPUT_MOUSE=1"
                            | "E:ID_INPUT_TOUCHPAD=1"
                            | "E:ID_INPUT_POINTINGSTICK=1"
                            | "E:ID_INPUT_TRACKBALL=1"
                    )
                }),
                tablet: data.lines().any(|line| line == "E:ID_INPUT_TABLET=1"),
            })
        })
        .collect()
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

pub(crate) fn scan() -> Result<Vec<HostDevice>> {
    let inputs = inputs();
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
        devices.push(HostDevice {
            device: UsbDevice {
                vendor: u16::from_str_radix(&vendor, 16)?,
                product: u16::from_str_radix(&product, 16)?,
                bus: bus.parse()?,
                address: address.parse()?,
                name: read(&path, "product").unwrap_or_else(|| format!("USB {vendor}:{product}")),
            },
            reserved: reserved(&path, &inputs).unwrap_or(true),
        });
    }
    Ok(devices)
}

pub(crate) fn check(devices: &[HostDevice], target: &UsbDevice) -> Result<()> {
    let host = devices
        .iter()
        .find(|h| h.device.bus == target.bus && h.device.address == target.address)
        .context("This USB device is disconnected. Reconnect it and reopen USB.")?;
    ensure!(
        host.device.vendor == target.vendor && host.device.product == target.product,
        "The USB device at this address changed. Reopen USB and select it again."
    );
    ensure!(!host.reserved, "This device is reserved for host input. Click the VM display to use the virtual keyboard and pointer.");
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
}
