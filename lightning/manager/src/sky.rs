//! Module: lightning.manager.sky
//! Purpose: Keep the window's gradient as a finished picture for every place that shows it.
//! Created: 2026-12-25
//! Architecture: The style sheet still defines the gradient. Computing it for each redraw took
//! most of a guest frame's time, so it is computed once per size, small, and then enlarged.
use crate::{
    corners::Method,
    display::{
        picture::{self, Order, Source, Target, PIXEL_BYTES},
        Display,
    },
    tiles::{self, Scale, Tile},
    widgets::{self, Panel, StyleSource, UiResult},
};
use hextk::{
    geometry::{PixelDimensions, PixelRect},
    scaling::ScaleFactor,
    surface::{CpuSurface, RgbaPixel},
    widget::WidgetDrawContext,
    GdkRectangle,
};
use std::{cell::RefCell, rc::Rc};

/// A smooth gradient loses nothing with this many times fewer pixels on each side.
const SHRINK: u32 = 4;

/// An opaque rectangle with rounded corners.
#[derive(Clone, Copy)]
pub struct Shape {
    pub area: PixelRect,
    pub radius: u32,
}

impl Shape {
    /// Whether a part lies inside, clear of all four corners.
    pub fn hides(&self, part: PixelRect) -> bool {
        let radius = i64::from(self.radius);
        let within = |across: i64, along: i64| {
            part.x() >= self.area.x() + across
                && part.right() <= self.area.right() - across
                && part.y() >= self.area.y() + along
                && part.bottom() <= self.area.bottom() - along
        };
        within(radius, 0) || within(0, radius)
    }
}

#[derive(Default)]
struct Picture {
    size: (i32, i32),
    scale: Scale,
    corner: u32,
    tiles: Vec<Tile>,
}

pub struct Sky {
    source: StyleSource,
    corners: Method,
    panel: RefCell<Option<Panel>>,
    picture: RefCell<Picture>,
}

impl Sky {
    pub fn new(source: &StyleSource, corners: Method) -> Rc<Self> {
        Rc::new(Self {
            source: source.clone(),
            corners,
            panel: RefCell::default(),
            picture: RefCell::default(),
        })
    }

    pub fn source(&self) -> &StyleSource {
        &self.source
    }

    /// Paint the whole window's gradient with its top left corner at the given place.
    pub fn paint(&self, context: &WidgetDrawContext, origin: (i32, i32)) -> UiResult {
        self.paint_around(context, origin, None)
    }

    /// Paint the gradient, except strips whose damaged part lies behind an opaque shape. HexTk sends
    /// drawn pictures to the graphics card again for each frame, even where nobody can see them.
    fn paint_around(
        &self,
        context: &WidgetDrawContext,
        origin: (i32, i32),
        shape: Option<Shape>,
    ) -> UiResult {
        if shape.is_some_and(|shape| shape.hides(context.clip)) {
            return Ok(());
        }
        let widget = self.source.window.widget();
        let area = widget.allocation();
        let size = (area.width.max(1), area.height.max(1));
        let scale = tiles::scale(&widget);
        let corner = self.corners.painted_radius(&self.source.window);
        let current = {
            let picture = self.picture.borrow();
            (picture.size, picture.scale, picture.corner) == (size, scale, corner)
        };

        if !current {
            let tiles = self.render(size, scale, corner)?;
            self.picture.replace(Picture {
                size,
                scale,
                corner,
                tiles,
            });
        }
        for tile in &self.picture.borrow().tiles {
            let Some(part) = tile.damaged(context, origin)? else {
                continue;
            };
            if !shape.is_some_and(|shape| shape.hides(part)) {
                tile.draw(context, origin)?;
            }
        }
        Ok(())
    }

    fn render(
        &self,
        (width, height): (i32, i32),
        scale: Scale,
        corner: u32,
    ) -> UiResult<Vec<Tile>> {
        if self.panel.borrow().is_none() {
            let panel = widgets::painted_panel(&self.source, "ql-sky")?;
            self.panel.replace(Some(panel));
        }
        let panel = self.panel.borrow();
        let panel = panel.as_ref().ok_or("No gradient panel")?;
        let whole = PixelDimensions::new(width as u32, height as u32)?;
        let small = PixelDimensions::new(
            whole.width().div_ceil(SHRINK),
            whole.height().div_ceil(SHRINK),
        )?;
        let surface = Rc::new(RefCell::new(CpuSurface::new(
            small,
            RgbaPixel::TRANSPARENT,
        )?));
        let context = WidgetDrawContext::new(surface.clone(), whole.bounds())
            .with_direct_surface(true)
            .with_scale(ScaleFactor::new(1, SHRINK)?)?;
        let area = GdkRectangle {
            x: 0,
            y: 0,
            width,
            height,
        };
        widgets::paint_panel(panel, area, &context)?;
        let bytes: Vec<u8> = surface
            .borrow()
            .pixels()
            .iter()
            .flat_map(|pixel| [pixel.red, pixel.green, pixel.blue, u8::MAX])
            .collect();
        let source = Source {
            width: small.width(),
            height: small.height(),
            stride: small.width() as usize * PIXEL_BYTES,
            order: Order::Red,
            flipped: false,
            bytes: &bytes,
        };
        let physical = |value: u32| (value * scale.0).div_ceil(scale.1);
        let target = Target {
            width: physical(whole.width()),
            height: physical(whole.height()),
            radius: physical(corner),
            step: scale.0,
            fill_text: false,
        };
        picture::stretch(&source, target)
            .into_iter()
            .map(|strip| {
                let place = tiles::logical(strip.area, scale);
                Tile::new(strip, place)
            })
            .collect()
    }
}

/// Draw the gradient under everything in the window, except behind the guest display.
pub fn attach(sky: &Rc<Sky>, display: &Display) -> UiResult {
    let shown = sky.clone();
    let display = display.clone();
    sky.source.window.widget().connect_draw(move |draw| {
        widgets::report(shown.paint_around(&draw.context, (0, 0), display.shape()));
        false
    })?;
    Ok(())
}
