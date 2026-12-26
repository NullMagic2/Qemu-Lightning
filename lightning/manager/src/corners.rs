//! Module: lightning.manager.corners
//! Purpose: Give the manager window its rounded corners with nothing opaque outside them.
//! Created: 2026-12-25
//! Architecture: Where the desktop blends windows, sky.rs leaves the corners transparent. An X11
//! desktop without a compositor cannot blend, so there the window's outline itself is cut.
use crate::widgets::{report, UiResult};
use hextk::{
    gdk_desktop::GdkNativeDisplay,
    gdk_window::GdkWindowRegion,
    geometry::{GdkRectangle, PixelRect},
    Window,
};

/// The window's corner radius in the design, in logical pixels.
const RADIUS: u32 = 20;
/// How the desktop can show round corners.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Method {
    Blend,
    Cut,
}

impl Method {
    pub fn of(display: &GdkNativeDisplay) -> Self {
        if display.is_wayland() || display.get_default_screen().is_composited() {
            Self::Blend
        } else {
            Self::Cut
        }
    }

    /// The radius of the corners that the gradient itself must leave out.
    /// Under a cut outline it stays square, so no half-transparent pixel turns dark.
    pub fn painted_radius(self, window: &Window) -> u32 {
        match self {
            Self::Blend => radius(window),
            Self::Cut => 0,
        }
    }

    /// Keep a cut outline in step with the window's size.
    pub fn connect(self, window: &Window) -> UiResult {
        if self == Self::Blend {
            return Ok(());
        }
        let target = window.downgrade();
        window.widget().connect_size_allocate(move |area| {
            if let Some(window) = target.upgrade() {
                report(cut(&window, *area));
            }
        })?;
        Ok(())
    }
}

/// The present corner radius. A window that fills the screen has square corners.
pub fn radius(window: &Window) -> u32 {
    if window.is_maximized() || window.is_fullscreen() {
        0
    } else {
        RADIUS
    }
}

fn cut(window: &Window, area: GdkRectangle) -> UiResult {
    if !window.widget().get_realized() {
        return Ok(());
    }
    let size = (area.width.max(1) as u32, area.height.max(1) as u32);
    let rows = outline(size, radius(window))?;
    window
        .widget()
        .input_shape_combine_region(Some(&GdkWindowRegion::new(rows)))?;
    Ok(())
}

/// The rounded rectangle as rows; the straight middle part is one rectangle.
pub fn outline((width, height): (u32, u32), radius: u32) -> UiResult<Vec<PixelRect>> {
    let radius = radius.min(width / 2).min(height / 2);
    let mut rows = Vec::with_capacity(2 * radius as usize + 1);

    for row in 0..radius {
        let inset = inset(radius, row);
        let wide = width - 2 * inset;
        rows.push(PixelRect::new(inset.into(), row.into(), wide, 1)?);
        rows.push(PixelRect::new(
            inset.into(),
            (height - 1 - row).into(),
            wide,
            1,
        )?);
    }
    if height > 2 * radius {
        rows.push(PixelRect::new(
            0,
            radius.into(),
            width,
            height - 2 * radius,
        )?);
    }
    Ok(rows)
}

/// How many pixels the curve leaves out at each end of a row, measured at the row's middle.
fn inset(radius: u32, row: u32) -> u32 {
    let radius = f64::from(radius);
    let rise = radius - f64::from(row) - 0.5;
    (radius - (radius * radius - rise * rise).sqrt()).round() as u32
}
