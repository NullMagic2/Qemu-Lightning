//! Module: lightning.manager.shortcut
//! Purpose: Persist, format and match the customizable display shortcuts.
//! Created: 2026-12-25
//! Architecture: Plain key-value + modifier bitmask stored under the user's config directory,
//! matching the same persistence style as `i18n.rs`.
use crate::{keys::value, paths};
use std::{cell::Cell, io, path::Path};

pub const SHIFT: u32 = 1 << 0;
pub const CONTROL: u32 = 1 << 2;
pub const ALT: u32 = 1 << 3;
pub const SUPER: u32 = 1 << 26;
/// Ignore CapsLock, NumLock and mouse button bits when matching shortcuts.
pub const MODIFIER_MASK: u32 = SHIFT | CONTROL | ALT | SUPER;

const F11: u32 = value::F1 + 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub modifiers: u32,
    pub keyval: u32,
}

impl Shortcut {
    pub const DEFAULT: Self = Self {
        modifiers: CONTROL | ALT,
        keyval: value::ENTER,
    };

    pub const RELEASE: Self = Self {
        modifiers: CONTROL | ALT,
        keyval: value::F,
    };

    pub const QUIT: Self = Self {
        modifiers: CONTROL,
        keyval: value::Q,
    };

    pub fn new(modifiers: u32, keyval: u32) -> Option<Self> {
        if is_modifier_key(keyval) || keyval == 0 || keyval == value::ESCAPE {
            return None;
        }
        let keyval = normalize_keyval(keyval);
        let modifiers = modifiers & MODIFIER_MASK;
        // Require a modifier unless it is a function key (F1..F12), so plain typing never
        // hijacks normal keys inside the manager or guest.
        let function_key = (value::F1..=value::F12).contains(&keyval);
        if modifiers == 0 && !function_key {
            return None;
        }
        Some(Self { modifiers, keyval })
    }

    pub fn matches(self, state: u32, keyval: u32) -> bool {
        (state & MODIFIER_MASK) == self.modifiers && normalize_keyval(keyval) == self.keyval
    }

    pub fn label(self) -> String {
        let mut parts = Vec::with_capacity(5);
        if self.modifiers & CONTROL != 0 {
            parts.push("Ctrl".to_owned());
        }
        if self.modifiers & ALT != 0 {
            parts.push("Alt".to_owned());
        }
        if self.modifiers & SHIFT != 0 {
            parts.push("Shift".to_owned());
        }
        if self.modifiers & SUPER != 0 {
            parts.push("Super".to_owned());
        }
        parts.push(key_name(self.keyval));
        parts.join("+")
    }

    pub fn parse(text: &str) -> Option<Self> {
        let mut modifiers = 0u32;
        let mut key = None;
        for raw in text.split('+') {
            let token = raw.trim();
            if token.is_empty() {
                continue;
            }
            match token.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => modifiers |= CONTROL,
                "alt" => modifiers |= ALT,
                "shift" => modifiers |= SHIFT,
                "super" | "meta" | "win" => modifiers |= SUPER,
                _ => {
                    if key.is_some() {
                        return None;
                    }
                    key = parse_key_name(token);
                }
            }
        }
        Self::new(modifiers, key?)
    }
}

pub fn is_modifier_key(keyval: u32) -> bool {
    matches!(
        keyval,
        0xffe1
            ..=0xffee // Shift, Control, Caps/Shift Lock, Meta, Alt, Super, Hyper
            | 0xfe03 // ISO_Level3_Shift (AltGr)
            | 0xff7f // Num_Lock
    )
}

fn normalize_keyval(keyval: u32) -> u32 {
    if (b'A' as u32..=b'Z' as u32).contains(&keyval) {
        keyval + 32
    } else if keyval == value::PAD_ENTER {
        value::ENTER
    } else {
        keyval
    }
}

fn key_name(keyval: u32) -> String {
    match keyval {
        value::ENTER => "Enter".into(),
        value::TAB => "Tab".into(),
        value::BACKSPACE => "Backspace".into(),
        value::DELETE => "Delete".into(),
        value::HOME => "Home".into(),
        value::END => "End".into(),
        value::PAGE_UP => "PageUp".into(),
        value::PAGE_DOWN => "PageDown".into(),
        value::LEFT => "Left".into(),
        value::UP => "Up".into(),
        value::RIGHT => "Right".into(),
        value::DOWN => "Down".into(),
        0x20 => "Space".into(),
        0x2b => "Plus".into(),
        value::F1..=value::F12 => format!("F{}", keyval - value::F1 + 1),
        0x21..=0x7e => char::from_u32(keyval)
            .map(|c| c.to_ascii_uppercase().to_string())
            .unwrap_or_else(|| format!("0x{keyval:x}")),
        _ => format!("0x{keyval:x}"),
    }
}

fn parse_key_name(token: &str) -> Option<u32> {
    let lower = token.to_ascii_lowercase();
    match lower.as_str() {
        "enter" | "return" => return Some(value::ENTER),
        "tab" => return Some(value::TAB),
        "backspace" => return Some(value::BACKSPACE),
        "delete" | "del" => return Some(value::DELETE),
        "home" => return Some(value::HOME),
        "end" => return Some(value::END),
        "pageup" => return Some(value::PAGE_UP),
        "pagedown" => return Some(value::PAGE_DOWN),
        "left" => return Some(value::LEFT),
        "up" => return Some(value::UP),
        "right" => return Some(value::RIGHT),
        "down" => return Some(value::DOWN),
        "space" => return Some(0x20),
        "plus" => return Some(0x2b),
        "f11" => return Some(F11),
        _ => {}
    }
    if let Some(num) = lower.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()) {
        if (1..=12).contains(&num) {
            return Some(value::F1 + num - 1);
        }
    }
    if let Some(hex) = lower.strip_prefix("0x") {
        return u32::from_str_radix(hex, 16).ok();
    }
    let mut chars = token.chars();
    let ch = chars.next()?;
    if chars.next().is_none() && ch.is_ascii_graphic() {
        return Some(normalize_keyval(ch as u32));
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binding {
    Fullscreen,
    Release,
}

impl Binding {
    pub fn title(self) -> &'static str {
        match self {
            Self::Fullscreen => "Fullscreen shortcut",
            Self::Release => "Release mouse and keyboard",
        }
    }

    pub fn default_key(self) -> Shortcut {
        match self {
            Self::Fullscreen => Shortcut::DEFAULT,
            Self::Release => Shortcut::RELEASE,
        }
    }

    pub fn key(self) -> Shortcut {
        match self {
            Self::Fullscreen => current(),
            Self::Release => release(),
        }
    }

    pub fn conflicts(self, key: Shortcut) -> bool {
        key == Shortcut::QUIT
            || key
                == match self {
                    Self::Fullscreen => release(),
                    Self::Release => current(),
                }
    }

    pub fn set(self, key: Shortcut) -> io::Result<()> {
        self.save_in(&paths::configuration().join("qemu-lightning"), key)
    }

    fn save_in(self, dir: &Path, key: Shortcut) -> io::Result<()> {
        if self.conflicts(key) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Shortcut already in use",
            ));
        }
        let pair = match self {
            Self::Fullscreen => (key, release()),
            Self::Release => (current(), key),
        };
        std::fs::create_dir_all(dir)?;
        std::fs::write(
            dir.join("display-shortcuts"),
            format!("{}\n{}\n", pair.0.label(), pair.1.label()),
        )?;
        BINDINGS.set(pair);
        Ok(())
    }
}

thread_local! {
    static BINDINGS: Cell<(Shortcut, Shortcut)> = const { Cell::new((Shortcut::DEFAULT, Shortcut::RELEASE)) };
}

fn read_in(dir: &Path) -> (Shortcut, Shortcut) {
    let parse = |text: &str| Shortcut::parse(text).filter(|k| *k != Shortcut::QUIT);
    if let Ok(saved) = std::fs::read_to_string(dir.join("display-shortcuts")) {
        let mut lines = saved.lines();
        if let (Some(full), Some(release)) =
            (lines.next().and_then(parse), lines.next().and_then(parse))
        {
            if full != release {
                return (full, release);
            }
        }
    }
    // Preserve the old fullscreen preference unless the release key now owns it.
    let full = std::fs::read_to_string(dir.join("fullscreen-shortcut"))
        .ok()
        .and_then(|s| parse(s.trim()))
        .filter(|k| *k != Shortcut::RELEASE)
        .unwrap_or(Shortcut::DEFAULT);
    (full, Shortcut::RELEASE)
}

pub fn load() {
    BINDINGS.set(read_in(&paths::configuration().join("qemu-lightning")));
}

pub fn current() -> Shortcut {
    BINDINGS.get().0
}

pub fn release() -> Shortcut {
    BINDINGS.get().1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_binding_migrates_persists_and_rejects_conflicts() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let old = dir.join("fullscreen-shortcut");
        std::fs::write(&old, "Ctrl+Alt+F").unwrap();
        assert_eq!(read_in(dir), (Shortcut::DEFAULT, Shortcut::RELEASE));
        std::fs::write(&old, "Alt+Enter").unwrap();
        let full = Shortcut::parse("Alt+Enter").unwrap();
        BINDINGS.set(read_in(dir));
        assert_eq!(current(), full);
        let custom = Shortcut::parse("Ctrl+Shift+R").unwrap();
        Binding::Release.save_in(dir, custom).unwrap();
        assert!(Binding::Fullscreen.save_in(dir, custom).is_err());
        assert!(Binding::Release.save_in(dir, Shortcut::QUIT).is_err());
        assert_eq!(read_in(dir), (full, custom));
        assert_eq!(release(), custom);
        Binding::Release.save_in(dir, Shortcut::RELEASE).unwrap();
        assert_eq!(read_in(dir), (full, Shortcut::RELEASE));
        BINDINGS.set((Shortcut::DEFAULT, Shortcut::RELEASE));
    }

    #[test]
    fn default_and_custom_shortcuts_roundtrip() {
        assert_eq!(Shortcut::DEFAULT.label(), "Ctrl+Alt+Enter");
        assert!(!Shortcut::DEFAULT.matches(0, F11));
        assert!(Shortcut::DEFAULT.matches(CONTROL | ALT, value::ENTER));
        assert_eq!(Shortcut::parse("Ctrl+Alt+F"), Some(Shortcut::RELEASE));
        assert!(Shortcut::RELEASE.matches(CONTROL | ALT, value::F));
        assert!(Shortcut::RELEASE.matches(CONTROL | ALT | (1 << 1), b'F' as u32));
        assert!(!Shortcut::RELEASE.matches(CONTROL, value::F));

        let f11 = Shortcut::parse("F11").expect("F11 should parse");
        assert_eq!(f11.label(), "F11");
        assert!(f11.matches(0, F11));
        assert!(f11.matches(1 << 4, F11)); // NumLock ignored

        let alt_enter = Shortcut::parse("Alt+Enter").expect("Alt+Enter should parse");
        assert_eq!(alt_enter.label(), "Alt+Enter");
        assert!(alt_enter.matches(ALT, value::ENTER));
        assert!(alt_enter.matches(ALT, value::PAD_ENTER));

        // Plain non-function keys and Escape are rejected.
        assert_eq!(Shortcut::new(0, value::F), None);
        assert_eq!(Shortcut::new(0, value::ESCAPE), None);
        assert_eq!(Shortcut::new(CONTROL, value::CONTROL_LEFT), None);

        // Standard Quit shortcut (Ctrl+Q) matches regardless of CapsLock/NumLock.
        assert_eq!(Shortcut::QUIT.label(), "Ctrl+Q");
        assert!(Shortcut::QUIT.matches(CONTROL, value::Q));
        assert!(Shortcut::QUIT.matches(CONTROL | (1 << 1), b'Q' as u32));
        assert!(!Shortcut::QUIT.matches(CONTROL | ALT, value::Q));
    }
}
