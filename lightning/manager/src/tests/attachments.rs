//! Module: lightning.manager.tests.attachments
//! Purpose: Check storage editing.
//! Created: 2026-12-25
//! Architecture: Round trips between a machine and the edited list.
use crate::{
    attachments::{Attachments, Device, Kind},
    model::{Machine, MAX_DISKS, MAX_FLOPPY_DRIVES, MAX_OPTICAL_DRIVES},
};
use std::path::PathBuf;

fn device(kind: Kind, path: &str) -> Device {
    let mut disk = kind.blank();
    disk.path = path.into();
    Device { kind, disk }
}

#[test]
fn devices_survive_a_round_trip() {
    let list = Attachments(vec![
        device(Kind::Hdd, "/a.qcow2"),
        device(Kind::Ssd, "/b.qcow2"),
        device(Kind::Optical, "/setup.iso"),
        device(Kind::Optical, "/tools.iso"),
        device(Kind::Floppy, "/boot.img"),
    ]);
    let mut machine = Machine::new("Test".into());
    list.apply(&mut machine);
    assert_eq!(machine.disks.len(), 2);
    assert_eq!(machine.iso, Some(PathBuf::from("/setup.iso")));
    assert_eq!(machine.optical, [PathBuf::from("/tools.iso")]);
    assert_eq!(Attachments::of(&machine), list);
}

#[test]
fn hard_and_solid_state_disks_share_one_limit() {
    let mut list = Attachments::default();
    assert!(!list.has_disk());

    for index in 0..MAX_DISKS {
        assert_eq!(list.full(Kind::Hdd), None);
        let kind = if index % 2 == 0 { Kind::Hdd } else { Kind::Ssd };
        list.0.push(device(kind, "/disk"));
    }
    assert!(list.has_disk());
    assert_eq!(list.full(Kind::Hdd), Some(MAX_DISKS));
    assert_eq!(list.full(Kind::Ssd), Some(MAX_DISKS));
    assert_eq!(list.full(Kind::Optical), None);
}

#[test]
fn removable_drives_have_their_own_limits() {
    let fill = |kind, count| Attachments(vec![device(kind, "/medium"); count]);
    let optical = fill(Kind::Optical, MAX_OPTICAL_DRIVES);
    let floppies = fill(Kind::Floppy, MAX_FLOPPY_DRIVES);
    assert_eq!(optical.full(Kind::Optical), Some(MAX_OPTICAL_DRIVES));
    assert_eq!(floppies.full(Kind::Floppy), Some(MAX_FLOPPY_DRIVES));
}
