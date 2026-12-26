//! Module: lightning.manager.attachments
//! Purpose: Hold the storage devices of a machine while they are being edited.
//! Created: 2026-12-25
//! Architecture: Plain data between the saved machine and the storage form. Removing a device only
//! detaches it; no image file is ever deleted here.
use crate::model::{Disk, DiskKind, Machine, MAX_DISKS, MAX_FLOPPY_DRIVES, MAX_OPTICAL_DRIVES};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Hdd,
    Ssd,
    Optical,
    Floppy,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Hdd, Self::Ssd, Self::Optical, Self::Floppy];

    pub fn add_title(self) -> &'static str {
        match self {
            Self::Hdd => "Add HDD",
            Self::Ssd => "Add SSD",
            Self::Optical => "Add CD/DVD",
            Self::Floppy => "Add floppy",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Self::Hdd => "HDD",
            Self::Ssd => "SSD",
            Self::Optical => "CD/DVD",
            Self::Floppy => "Floppy",
        }
    }

    /// Hard disks and solid-state disks share one limit.
    fn group(self) -> (Self, usize) {
        match self {
            Self::Hdd | Self::Ssd => (Self::Hdd, MAX_DISKS),
            Self::Optical => (Self::Optical, MAX_OPTICAL_DRIVES),
            Self::Floppy => (Self::Floppy, MAX_FLOPPY_DRIVES),
        }
    }

    /// A device of this kind with nothing chosen yet.
    pub fn blank(self) -> Disk {
        Disk {
            kind: if self == Self::Ssd {
                DiskKind::Ssd
            } else {
                DiskKind::Hdd
            },
            path: PathBuf::new(),
            format: if matches!(self, Self::Optical | Self::Floppy) {
                "raw"
            } else {
                "qcow2"
            }
            .into(),
            read_only: self == Self::Optical,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub kind: Kind,
    pub disk: Disk,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attachments(pub Vec<Device>);

impl Attachments {
    pub fn of(machine: &Machine) -> Self {
        let disks = machine.disks.iter().map(|disk| Device {
            kind: if disk.kind == DiskKind::Ssd {
                Kind::Ssd
            } else {
                Kind::Hdd
            },
            disk: disk.clone(),
        });
        let optical = machine
            .iso
            .iter()
            .chain(&machine.optical)
            .map(|path| Device {
                kind: Kind::Optical,
                disk: Disk {
                    path: path.clone(),
                    ..Kind::Optical.blank()
                },
            });
        let floppies = machine.floppies.iter().map(|disk| Device {
            kind: Kind::Floppy,
            disk: disk.clone(),
        });
        Self(disks.chain(optical).chain(floppies).collect())
    }

    /// The device limit that adding one more of this kind would exceed.
    pub fn full(&self, kind: Kind) -> Option<usize> {
        let (group, limit) = kind.group();
        let used = self
            .0
            .iter()
            .filter(|device| device.kind.group().0 == group)
            .count();
        (used >= limit).then_some(limit)
    }

    pub fn has_disk(&self) -> bool {
        self.0
            .iter()
            .any(|device| matches!(device.kind, Kind::Hdd | Kind::Ssd))
    }

    /// Store the devices. The first optical medium keeps the installation port.
    pub fn apply(&self, machine: &mut Machine) {
        let of = |kinds: &[Kind]| -> Vec<Disk> {
            self.0
                .iter()
                .filter(|device| kinds.contains(&device.kind))
                .map(|device| device.disk.clone())
                .collect()
        };
        machine.disks = of(&[Kind::Hdd, Kind::Ssd]);
        machine.floppies = of(&[Kind::Floppy]);
        let mut optical = of(&[Kind::Optical]).into_iter().map(|disk| disk.path);
        machine.iso = optical.next();
        machine.optical = optical.collect();
    }
}
