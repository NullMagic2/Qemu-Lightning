//! Module: lightning.manager.icons
//! Purpose: Draw the design's line icons, guest logos and application icon as crisp images.
//! Created: 2026-10-08
//! Architecture: SVG sources are compiled in and rendered once per size and colour. The rendered
//! pixels are shared, so repeated page builds cost no drawing.
use crate::{
    look::Look,
    model::{Firmware, Machine},
    widgets::UiResult,
};
use hextk::{
    geometry::PixelDimensions,
    image::{Image, ImagePixels},
    svg::SvgDocument,
};
use std::{cell::RefCell, collections::HashMap, sync::Arc};

pub const APPLICATION_ICON: &str =
    include_str!("../assets/icons/hicolor/scalable/apps/qemu-lightning.svg");
pub const SIZE: u32 = 22;
/// Rendered pixels per logical one, enough for the largest usual display scale.
const DENSITY: u32 = 3;
const STROKE: f32 = 2.0;
const HEAVY_STROKE: f32 = 3.0;
const ON_ACCENT: u32 = 0xffffff;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Glyph {
    Close,
    Minimize,
    Maximize,
    Unmaximize,
    Down,
    Previous,
    Next,
    Up,
    Search,
    Plus,
    Folder,
    Pause,
    Power,
    Play,
    Restart,
    Expand,
    Restore,
    Display,
    Cpu,
    Memory,
    Disk,
    Speed,
    Snapshots,
    Usb,
    Apps,
    Settings,
    Network,
    Wifi,
    WifiOff,
    Sound,
    Muted,
    Keyboard,
    Copy,
    Trash,
    Text,
    Check,
    Lock,
    Info,
}

/// Which theme colour an icon takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ink {
    Normal,
    Dim,
    Accent,
}

fn outline(glyph: Glyph) -> &'static str {
    match glyph {
        Glyph::Close => "M5 5l14 14M5 19 19 5",
        Glyph::Minimize => "M5 16h14",
        Glyph::Maximize => "M5 5h14v14H5z",
        Glyph::Unmaximize => "M8 8V4h12v12h-4M4 8h12v12H4z",
        Glyph::Up => "m6 15 6-6 6 6",
        Glyph::Previous => "M15 6l-6 6 6 6",
        Glyph::Next => "M9 6l6 6-6 6",
        Glyph::Down => "m6 9 6 6 6-6",
        Glyph::Search => "M18 10a7.5 7.5 0 1 1-15 0 7.5 7.5 0 0 1 15 0Zm-2.2 5.5L21 21",
        Glyph::Plus => "M12 4v16M4 12h16",
        Glyph::Folder => "M3 19V6q0-2 2-2h5l3 3h6q2 0 2 2v8q0 2-2 2ZM3 10h18",
        Glyph::Pause => "M8 5v14M16 5v14",
        Glyph::Power => "M12 2v10M6.5 5a9 9 0 1 0 11 0",
        Glyph::Play => "M6 4v16l14-8Z",
        Glyph::Restart => "M3 4v6h6M3 10a9 9 0 1 1 .9 7",
        Glyph::Expand => "M9 4H4v5M15 4h5v5M4 15v5h5M20 15v5h-5",
        Glyph::Restore => "M13 5v6h6M13 11l7-7M11 19v-6H5M11 13l-7 7",
        Glyph::Display => "M3 4h18v13H3zM12 17v4m-4 0h8",
        Glyph::Cpu => {
            "M5 5h14v14H5zM9 9h6v6H9zM9 2v3m6 0V2M9 19v3m6 0v-3M2 9h3m0 6H2m17-6h3m0 6h-3"
        }
        Glyph::Memory => "M2 5h20v12H2zM5 17v2m3-2v2m3-2v2m4-2v2m4-2v2M6 9v4m4-4v4m4-4v4m4-4v4",
        Glyph::Disk => "M2 14l3-9h14l3 9v4q0 2-2 2H4q-2 0-2-2zM2 14h20M6 17h1m3 0h1",
        Glyph::Speed => "M3 19a10 10 0 1 1 18 0H3ZM12 14l5-6M5 12h1m2-5 .7 1M12 5v1",
        Glyph::Snapshots => {
            "M6 7H4a2 2 0 0 0-2 2v9q0 2 2 2h16q2 0 2-2V9q0-2-2-2h-3l-2-3H9L7 7ZM16 13a4 4 0 1 1-8 0 4 4 0 0 1 8 0Z"
        }
        Glyph::Usb => {
            "M12 18V3m-2 2 2-3 2 3m-2 10L6 11V8m6 5 6-4V7m-1-2h2v2h-2ZM7 7a1 1 0 1 1-2 0 1 1 0 1 1 2 0ZM14 20a2 2 0 1 1-4 0 2 2 0 1 1 4 0Z"
        }
        Glyph::Apps => "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z",
        Glyph::Settings => {
            "M3 7h4m5 0h9M3 17h9m5 0h4M12 7a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0ZM17 17a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0Z"
        }
        Glyph::Wifi => "M2 8q10-9 20 0M5 12q7-7 14 0M8.5 15.5q3.5-3.5 7 0M12 19h.1",
        Glyph::WifiOff => "M3 3l18 18M2 8q1.5-1.5 3-2M10 4q6-1 12 4M5 12q2-2 4-2.5M15 9.5q2 .5 4 2.5M8.5 15.5q2-2 5-1.5M12 19h.1",
        Glyph::Network => "M9 3h6v5H9zM3 16h6v5H3zM15 16h6v5h-6zM12 8v4M6 16v-4h12v4",
        Glyph::Sound => "M3 9v6h4l5 4V5L7 9ZM16 9q2 3 0 6M19 6q4 6 0 12",
        Glyph::Muted => "M3 9v6h4l5 4V5L7 9ZM16 9l5 6M21 9l-5 6",
        Glyph::Keyboard => "M2 6h20v12H2zM6 10h1m3 0h1m3 0h1m3 0h1M7 14h10",
        Glyph::Copy => "M8 8h12v12H8zM16 8V4H4v12h4",
        Glyph::Trash => "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5m4-5v5",
        Glyph::Text => "M5 3h10l4 4v14H5zM8 11h8M8 15h8",
        Glyph::Check => "M4 12l6 6L20 6",
        Glyph::Lock => "M7 11V7a5 5 0 0 1 10 0v4M5 11h14v10H5z",
        Glyph::Info => "M12 2a10 10 0 1 0 0 20 10 10 0 1 0 0-20Zm0 9v5m0-8h.01",
    }
}

thread_local! {
    static CACHE: RefCell<HashMap<(String, u32, u32), Arc<ImagePixels>>> = RefCell::default();
    static COLORS: RefCell<Look> = RefCell::new(Look::default());
}

/// Use these colours for icons made from now on.
pub fn set_look(look: &Look) {
    COLORS.with(|value| *value.borrow_mut() = look.clone());
}

fn color(ink: Ink) -> u32 {
    COLORS.with(|look| match ink {
        Ink::Normal => look.borrow().ink,
        Ink::Dim => look.borrow().dim,
        Ink::Accent => ON_ACCENT,
    })
}

fn rendered(source: &str, width: u32, height: u32) -> UiResult<Arc<ImagePixels>> {
    let key = (source.to_owned(), width, height);

    if let Some(pixels) = CACHE.with(|cache| cache.borrow().get(&key).cloned()) {
        return Ok(pixels);
    }
    let pixels = Arc::new(SvgDocument::parse(source.as_bytes())?.render(
        width * DENSITY,
        height * DENSITY,
        None,
    )?);
    CACHE.with(|cache| cache.borrow_mut().insert(key, pixels.clone()));
    Ok(pixels)
}

/// Any SVG at a logical size.
pub fn picture(source: &str, width: u32, height: u32) -> UiResult<Image> {
    Ok(Image::new_from_scaled_pixels(
        rendered(source, width, height)?,
        PixelDimensions::new(width, height)?,
    )?)
}

pub fn glyph(glyph: Glyph, size: u32, ink: Ink) -> UiResult<Image> {
    let stroke = if glyph == Glyph::Pause {
        HEAVY_STROKE
    } else {
        STROKE
    };
    let source = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#{:06x}" stroke-width="{stroke}" stroke-linecap="round" stroke-linejoin="round"><path d="{}"/></svg>"##,
        color(ink),
        outline(glyph)
    );
    picture(&source, size, size)
}

/// The window icon in the sizes a desktop shows.
pub fn application() -> UiResult<Vec<Arc<ImagePixels>>> {
    // Together these stay below the 16 KiB that HexTk writes into one X11 property.
    const SIZES: [u32; 3] = [16, 32, 48];
    let document = SvgDocument::parse(APPLICATION_ICON.as_bytes())?;
    SIZES
        .into_iter()
        .map(|size| Ok(Arc::new(document.render(size, size, None)?)))
        .collect()
}

/// The guest system's logo, guessed from the machine's name and firmware.
pub fn guest(machine: &Machine) -> Option<&'static str> {
    let name = machine.name.to_lowercase();
    let named = |words: &[&str]| words.iter().any(|word| name.contains(word));

    if named(&["ubuntu"]) {
        Some(include_str!("../assets/logos/ubuntu.svg"))
    } else if named(&["fedora"]) {
        Some(include_str!("../assets/logos/fedora.svg"))
    } else if named(&["debian"]) {
        Some(include_str!("../assets/logos/debian.svg"))
    } else if named(&["windows", "win10", "win11"]) || machine.firmware == Firmware::WindowsSecure {
        Some(include_str!("../assets/logos/win.svg"))
    } else {
        None
    }
}
