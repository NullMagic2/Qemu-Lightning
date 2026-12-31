//! Module: lightning.manager.tiles
//! Purpose: Draw finished picture strips at exact physical pixels.
//! Created: 2026-12-25
//! Architecture: Shared by the guest display and the window's gradient. A tile keeps one native
//! image, so a repeated draw uploads nothing and scales nothing.
use crate::{
    display::picture::{Area, Strip},
    widgets::UiResult,
};
use hextk::{
    geometry::{PixelDimensions, PixelRect},
    scaling::ScaleFactor,
    widget::{WidgetDrawContext, WidgetState},
    GdkRectangle, Image,
};

/// Numerator and denominator of the display scale.
pub type Scale = (u32, u32);

pub fn scale(widget: &WidgetState) -> Scale {
    widget
        .get_scale_factor()
        .map_or((1, 1), |scale: ScaleFactor| {
            (scale.numerator(), scale.denominator())
        })
}

/// A physical area in the interface's logical units.
pub fn logical(area: Area, (above, below): Scale) -> GdkRectangle {
    let start = |value: u32| (value * below / above) as i32;
    let length = |value: u32| (value * below).div_ceil(above) as i32;
    GdkRectangle {
        x: start(area.x),
        y: start(area.y),
        width: length(area.width),
        height: length(area.height),
    }
}

/// One strip as an image with its place.
pub struct Tile {
    image: Image,
    place: GdkRectangle,
}

impl Tile {
    pub fn new(strip: Strip, place: GdkRectangle) -> UiResult<Self> {
        let size = PixelDimensions::new(place.width as u32, place.height as u32)?;
        let image = if size == strip.pixels.dimensions() {
            Image::new_from_pixels(strip.pixels)
        } else {
            Image::new_from_scaled_pixels(strip.pixels, size)?
        };
        image.widget().show()?;
        Ok(Self { image, place })
    }

    fn area(&self, (left, top): (i32, i32)) -> GdkRectangle {
        GdkRectangle {
            x: self.place.x + left,
            y: self.place.y + top,
            ..self.place
        }
    }

    /// The part of this tile that needs drawing again.
    pub fn damaged(
        &self,
        context: &WidgetDrawContext,
        origin: (i32, i32),
    ) -> UiResult<Option<PixelRect>> {
        let area = self.area(origin);
        let area = PixelRect::new(
            area.x.into(),
            area.y.into(),
            area.width.max(0) as u32,
            area.height.max(0) as u32,
        )?;
        Ok(area.intersection(context.clip))
    }

    /// Draw relative to an origin, unless the tile lies outside the damaged area.
    pub fn draw(&self, context: &WidgetDrawContext, origin: (i32, i32)) -> UiResult {
        if self.damaged(context, origin)?.is_none() {
            return Ok(());
        }
        let area = self.area(origin);
        if self.image.widget().allocation() != area {
            self.image.widget().size_allocate(area)?;
        }
        self.image.widget().draw(context)?;
        Ok(())
    }
}
