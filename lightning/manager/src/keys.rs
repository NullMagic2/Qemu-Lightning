//! Module: lightning.manager.keys
//! Purpose: Translate host keys for the guest's three input paths.
//! Created: 2026-12-25
//! Architecture: Pure tables without toolkit state. Desktop key values become Windows virtual keys
//! for seamless windows; hardware codes become evdev codes or PC scan codes for the display.

/// Hardware codes are evdev codes plus this constant on X11 and Wayland alike.
const EVDEV_OFFSET: u16 = 8;
/// Below this evdev code, PC scan codes are the same numbers.
const FIRST_DIFFERENT: u32 = 89;
const EXTENDED: u32 = 0x80;

/// X11 names of the keys this program reacts to itself.
pub mod value {
    pub const F: u32 = 0x66;
    pub const Q: u32 = 0x71;
    pub const BACKSPACE: u32 = 0xff08;
    pub const TAB: u32 = 0xff09;
    pub const ENTER: u32 = 0xff0d;
    pub const ESCAPE: u32 = 0xff1b;
    pub const HOME: u32 = 0xff50;
    pub const LEFT: u32 = 0xff51;
    pub const UP: u32 = 0xff52;
    pub const RIGHT: u32 = 0xff53;
    pub const DOWN: u32 = 0xff54;
    pub const PAGE_UP: u32 = 0xff55;
    pub const PAGE_DOWN: u32 = 0xff56;
    pub const END: u32 = 0xff57;
    pub const PAD_ENTER: u32 = 0xff8d;
    pub const F1: u32 = 0xffbe;
    pub const F12: u32 = 0xffc9;
    pub const SHIFT_LEFT: u32 = 0xffe1;
    pub const SHIFT_RIGHT: u32 = 0xffe2;
    pub const CONTROL_LEFT: u32 = 0xffe3;
    pub const CONTROL_RIGHT: u32 = 0xffe4;
    pub const ALT_LEFT: u32 = 0xffe9;
    pub const ALT_RIGHT: u32 = 0xffea;
    pub const DELETE: u32 = 0xffff;
}

/// The Windows virtual key for keys that produce no text.
pub fn windows_key(key: u32) -> Option<u32> {
    const FIRST_FUNCTION: u32 = 112;
    Some(match key {
        value::BACKSPACE => 8,
        value::TAB => 9,
        value::ENTER | value::PAD_ENTER => 13,
        value::SHIFT_LEFT | value::SHIFT_RIGHT => 16,
        value::CONTROL_LEFT | value::CONTROL_RIGHT => 17,
        value::ALT_LEFT | value::ALT_RIGHT => 18,
        value::ESCAPE => 27,
        value::PAGE_UP => 33,
        value::PAGE_DOWN => 34,
        value::END => 35,
        value::HOME => 36,
        value::LEFT => 37,
        value::UP => 38,
        value::RIGHT => 39,
        value::DOWN => 40,
        value::DELETE => 46,
        value::F1..=value::F12 => key - value::F1 + FIRST_FUNCTION,
        _ => return None,
    })
}

pub fn evdev(hardware: u16) -> Option<u32> {
    hardware
        .checked_sub(EVDEV_OFFSET)
        .filter(|code| *code > 0)
        .map(u32::from)
}

/// PC set 1 scan code as QEMU's VNC server expects it; extended keys carry the high bit.
pub fn scan_code(evdev: u32) -> Option<u32> {
    /// Evdev code and the scan code that follows an E0 prefix.
    const EXTENDED_KEYS: [(u32, u32); 20] = [
        (96, 0x1c),
        (97, 0x1d),
        (98, 0x35),
        (99, 0x37),
        (100, 0x38),
        (102, 0x47),
        (103, 0x48),
        (104, 0x49),
        (105, 0x4b),
        (106, 0x4d),
        (107, 0x4f),
        (108, 0x50),
        (109, 0x51),
        (110, 0x52),
        (111, 0x53),
        (113, 0x20),
        (114, 0x2e),
        (115, 0x30),
        (125, 0x5b),
        (126, 0x5c),
    ];
    const MENU: (u32, u32) = (127, 0x5d);

    if evdev < FIRST_DIFFERENT {
        return (evdev > 0).then_some(evdev);
    }
    EXTENDED_KEYS
        .into_iter()
        .chain([MENU])
        .find(|(code, _)| *code == evdev)
        .map(|(_, scan)| scan | EXTENDED)
}
