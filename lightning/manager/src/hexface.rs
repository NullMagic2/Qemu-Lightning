//! Module: lightning.manager.hexface
//! Purpose: Notice a running Hexface desktop and take its colours for the manager window.
//! Created: 2026-12-25
//! Architecture: Reads the same environment and saved appearance files as Hexface's own windows.
//! Nothing links to Hexface, so the manager runs unchanged on every other desktop.
use crate::look::{mix, Look, Rgb};
use std::path::{Path, PathBuf};

/// Saved light or dark choice, and the start menu file that holds the accent.
const THEME_FILE: &str = "hexface-theme.json";
const EXTRA_FILE: &str = "appearance-extra.json";
const START_FILE: &str = "start.json";
/// Accents a user can pick instead of the wallpaper's own.
const ACCENTS: [Rgb; 3] = [0xc1186c, 0x6343ae, 0x007ad4];
const DARK_PANEL: Rgb = 0x201c2a;
const DARK_BASE: Rgb = 0x17141f;
/// How much of the wallpaper tone a dark surface keeps.
const DARK_TINT: f32 = 0.88;

/// One Verano wallpaper: gradient stops, hover and menu tones, and its accent.
struct Verano {
    stops: [Rgb; 3],
    hover: Rgb,
    menu: Rgb,
    accent: Rgb,
}

const OCASO: Verano = Verano {
    stops: [0xf1d2e1, 0xfad3db, 0xdfcde5],
    hover: 0xffe1e5,
    menu: 0xfff6f8,
    accent: 0xc1186c,
};
const BRISA: Verano = Verano {
    stops: [0xe9eee2, 0xedf2e7, 0xc7f0ec],
    hover: 0xbbf8ed,
    menu: 0xf4fcfa,
    accent: 0x007ad4,
};
const MANGO: Verano = Verano {
    stops: [0xfdedd5, 0xfeecd3, 0xfee8c5],
    hover: 0xfee082,
    menu: 0xfffaf2,
    accent: 0xcb1156,
};

fn environment(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// Hexface names itself as the desktop and gives its programs their own variables.
pub fn running() -> bool {
    let desktop = environment("XDG_CURRENT_DESKTOP").unwrap_or_default();
    desktop
        .split(':')
        .any(|part| part.eq_ignore_ascii_case("hexface"))
        || [
            "HEXFACE_SESSION_BIN",
            "HEXFACE_WAYLAND_WINDOWS",
            "HEXFACE_WINDOW_SOCKET",
        ]
        .into_iter()
        .any(|name| environment(name).is_some())
}

/// The file every Hexface setting sits beside.
fn configuration() -> PathBuf {
    environment("HEXTK_DESKTOP_SCALE_CONFIG").map_or_else(
        || crate::paths::configuration().join("hexface/display-scales.json"),
        PathBuf::from,
    )
}

fn read(path: &Path) -> Option<serde_json::Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn is_dark(configuration: &Path) -> bool {
    if let Some(variant) = read(&configuration.with_extension(THEME_FILE))
        .and_then(|value| value.get("variant")?.as_str().map(str::to_owned))
    {
        return variant == "dark";
    }
    read(&configuration.with_extension(EXTRA_FILE))
        .and_then(|value| value.get("theme")?.as_str().map(str::to_lowercase))
        .is_some_and(|theme| theme.ends_with("-dark") || theme.ends_with(":dark"))
}

fn chosen_accent(configuration: &Path) -> Option<Rgb> {
    let index = read(&configuration.with_extension(START_FILE))?
        .get("accent")?
        .as_u64()?;
    ACCENTS.get(usize::try_from(index).ok()?).copied()
}

/// The desktop's current look, or none when Hexface is not running.
pub fn look() -> Option<Look> {
    if !running() {
        return None;
    }
    let verano = match environment("HEXFACE_VERANO").as_deref() {
        Some("brisa") => BRISA,
        Some("mango") => MANGO,
        _ => OCASO,
    };
    let configuration = configuration();
    let accent = chosen_accent(&configuration).unwrap_or(verano.accent);
    Some(if is_dark(&configuration) {
        dark(&verano, accent)
    } else if verano.stops == OCASO.stops {
        // The design was drawn for this wallpaper, so only the accent is the user's.
        Look {
            accent,
            ..Look::default()
        }
    } else {
        light(&verano, accent)
    })
}

fn light(verano: &Verano, accent: Rgb) -> Look {
    const EVEN: f32 = 0.5;
    const SOFT: f32 = 0.35;
    let white = 0xffffff;
    let [first, middle, last] = verano.stops;
    Look {
        accent,
        sky: [first, middle, mix(middle, last, EVEN), last],
        glow: [mix(verano.hover, white, EVEN), mix(last, white, EVEN)],
        menu: [verano.menu, mix(last, white, SOFT)],
        hover: verano.hover,
        track: mix(last, white, SOFT),
        ..Look::default()
    }
}

fn dark(verano: &Verano, accent: Rgb) -> Look {
    let tinted = |base: Rgb, tone: Rgb| mix(base, tone, DARK_TINT);
    let [first, middle, last] = verano.stops;
    let panel = tinted(DARK_PANEL, middle);
    Look {
        dark: true,
        ink: 0xf1edf7,
        dim: 0xb9b1c9,
        accent,
        sky: [
            tinted(DARK_PANEL, first),
            panel,
            tinted(DARK_BASE, last),
            tinted(DARK_BASE, first),
        ],
        glow: [tinted(DARK_PANEL, verano.hover), tinted(DARK_BASE, last)],
        menu: [panel, tinted(DARK_PANEL, last)],
        hover: mix(panel, accent, 0.7),
        track: DARK_BASE,
        field: DARK_BASE,
        field_border: mix(panel, 0xffffff, 0.72),
    }
}
