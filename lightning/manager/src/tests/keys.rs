//! Module: lightning.manager.tests.keys
//! Purpose: Check the keyboard tables.
//! Created: 2026-12-25
//! Architecture: Compares with fixed codes from the PC, evdev and Windows tables.
use crate::keys::{evdev, scan_code, value, windows_key};

#[test]
fn hardware_codes_become_evdev_codes() {
    const LETTER_A: u16 = 38;
    assert_eq!(evdev(LETTER_A), Some(30));
    assert_eq!(evdev(8), None);
    assert_eq!(evdev(0), None);
}

#[test]
fn extended_keys_carry_the_high_bit() {
    assert_eq!(scan_code(30), Some(0x1e));
    // Right Control, Up and Delete follow an E0 prefix on a PC keyboard.
    assert_eq!(scan_code(97), Some(0x9d));
    assert_eq!(scan_code(103), Some(0xc8));
    assert_eq!(scan_code(111), Some(0xd3));
}

#[test]
fn keys_without_text_have_windows_codes() {
    assert_eq!(windows_key(value::F1), Some(0x70));
    assert_eq!(windows_key(value::F12), Some(0x7b));
    assert_eq!(windows_key(value::DELETE), Some(0x2e));
    assert_eq!(windows_key(value::F), None);
}
