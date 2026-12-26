//! Module: lightning.manager.screenshot
//! Purpose: Save the manager window as a PNG for release checks.
//! Created: 2026-12-25
//! Architecture: Draws the live widgets into memory, so it needs no desktop screenshot tool.
use crate::widgets::UiResult;
use hextk::{
    color::RgbProfile,
    geometry::PixelDimensions,
    png::{encode_png_rgba, PngEncodeOptions, MAX_PNG_BYTES},
    surface::{CpuSurface, RgbaPixel},
    widget::WidgetDrawContext,
    Window,
};
use std::{cell::RefCell, path::Path, rc::Rc};

pub fn save(window: &Window, path: &Path) -> UiResult {
    let area = window.widget().allocation();
    let size = PixelDimensions::new(area.width.max(1) as u32, area.height.max(1) as u32)?;
    let clear = RgbaPixel::new(0, 0, 0, 0);
    let surface = Rc::new(RefCell::new(CpuSurface::new(size, clear)?));
    let context = WidgetDrawContext::new(surface.clone(), size.bounds()).with_direct_surface(true);
    window.widget().draw(&context)?;
    let options = PngEncodeOptions {
        max_bytes: MAX_PNG_BYTES,
    };
    let picture = encode_png_rgba(size, surface.borrow().pixels(), RgbProfile::Srgb, options)?;
    std::fs::write(path, picture.into_bytes())?;
    Ok(())
}
