//! Module: lightning.manager.look
//! Purpose: Turn the Ocaso design's colours into one stylesheet for the whole window.
//! Created: 2026-12-25
//! Architecture: A Look is plain data. Outside Hexface it is the Ocaso design; hexface.rs supplies
//! the desktop's own colours. The rules live in assets/ocaso.css and name only the colours here.
use hextk::theme::{AccentColor, Theme, ThemeColor, ThemePalette, ThemeVariant};

const STYLE: &str = include_str!("../assets/ocaso.css");

/// Colour as 0xRRGGBB.
pub type Rgb = u32;

/// Strength of glass surfaces: near white on light, a faint veil on dark.
const LIGHT_GLASS: f32 = 1.0;
const DARK_GLASS: f32 = 0.13;
/// The grey of a machine that is off, as in the design.
const OFF_DOT: Rgb = 0x716e84;
const WHITE: Rgb = 0xffffff;
const PLUM: Rgb = 0x2a0018;

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub dark: bool,
    pub ink: Rgb,
    pub dim: Rgb,
    pub accent: Rgb,
    /// Window gradient from top to bottom.
    pub sky: [Rgb; 4],
    /// Warm glow at the right and pale glow over the library.
    pub glow: [Rgb; 2],
    pub menu: [Rgb; 2],
    pub hover: Rgb,
    pub track: Rgb,
    pub field: Rgb,
    pub field_border: Rgb,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            dark: false,
            ink: 0x0b0b26,
            dim: 0x64587c,
            accent: 0xba1259,
            sky: [0xf8cbdd, 0xf1d2e7, 0xe0ccf1, 0xcabbec],
            glow: [0xffc9c9, 0xe6d6f6],
            menu: [0xfff4fa, 0xf2eeff],
            hover: 0xe8d6ea,
            track: 0xe0ccf0,
            field: 0xffffff,
            field_border: 0xb7adc9,
        }
    }
}

/// Blend two colours; a weight of one returns the first.
pub fn mix(first: Rgb, second: Rgb, weight: f32) -> Rgb {
    let channel = |shift: u32| {
        let one = ((first >> shift) & 0xff) as f32;
        let two = ((second >> shift) & 0xff) as f32;
        ((one * weight + two * (1.0 - weight)).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

impl Look {
    pub fn css(&self) -> String {
        const ROSE_WEIGHT: f32 = 0.89;
        const DEPTH_WEIGHT: f32 = 0.86;
        let glass = if self.dark { DARK_GLASS } else { LIGHT_GLASS };
        let mut text = String::new();
        let mut define = |name: &str, color: Rgb| {
            text.push_str(&format!("@define-color {name} #{color:06x};\n"));
        };
        define("ql_ink", self.ink);
        define("ql_dim", self.dim);
        define("ql_off", if self.dark { self.dim } else { OFF_DOT });
        define("ql_accent", self.accent);
        define("ql_rose", mix(self.accent, WHITE, ROSE_WEIGHT));
        define("ql_depth", mix(self.accent, PLUM, DEPTH_WEIGHT));

        for (index, color) in self.sky.iter().enumerate() {
            define(&format!("ql_sky{index}"), *color);
        }
        define("ql_warm", self.glow[0]);
        define("ql_cool", self.glow[1]);
        define("ql_menu0", self.menu[0]);
        define("ql_menu1", self.menu[1]);
        define("ql_hover", self.hover);
        define("ql_track", self.track);
        define("ql_field", self.field);
        define("ql_field_border", self.field_border);
        text.push_str(&glass_levels(glass));
        text.push_str(STYLE);
        text
    }
}

/// Named white veils, from barely visible to opaque, scaled for the light or dark look.
fn glass_levels(strength: f32) -> String {
    const LEVELS: [u32; 9] = [7, 13, 27, 42, 47, 53, 68, 80, 95];
    LEVELS
        .iter()
        .map(|level| {
            let alpha = *level as f32 / 100.0 * strength;
            format!("@define-color ql_glass{level} rgba(255,255,255,{alpha:.3});\n")
        })
        .collect()
}

impl Look {
    /// HexTk's own theme in the same colours, for the widgets this window does not restyle.
    pub fn theme(&self) -> Theme {
        const BORDER: f64 = 0.35;
        let color = ThemeColor::from_hex;
        let variant = if self.dark {
            ThemeVariant::Dark
        } else {
            ThemeVariant::Light
        };
        let mut palette = ThemePalette::for_variant(variant);
        palette.surfaces.canvas = color(self.sky[2]);
        palette.surfaces.window = color(self.menu[1]);
        palette.surfaces.panel = color(self.sky[1]);
        palette.surfaces.popup = color(self.menu[0]);
        palette.surfaces.card = color(self.menu[0]);
        palette.surfaces.inset = color(self.field);
        palette.surfaces.elevated = color(self.menu[1]);
        palette.text.primary = color(self.ink);
        palette.text.secondary = color(self.dim);
        palette.borders.default = color(self.field_border);
        palette.borders.subtle = color(self.menu[1]).mix(color(self.field_border), BORDER);
        Theme::for_variant(variant)
            .with_palette(palette)
            .with_accent(AccentColor::from_hex(self.accent))
    }
}
