//! Module: lightning.manager.layers
//! Purpose: Keep the window gradient visible through scrolled pages and dialogs.
//! HexTk gives these widgets native windows. Paint the underlying panels
//! under a scrolled page and a softened snapshot behind a dialog.
use crate::{
    app::App,
    widgets::{self, report, Panel, UiResult},
};
use hextk::{
    color::RgbProfile,
    geometry::PixelDimensions,
    image::ImagePixels,
    scaling::ScaleFactor,
    scrolled_window::ScrolledWindow,
    surface::{CpuSurface, RgbaPixel},
    widget::{WidgetDrawContext, WidgetState},
    GdkRectangle, Image,
};
use std::{cell::RefCell, rc::Rc, sync::Arc};

/// Radius of the soft focus behind dialogs.
const BLUR: usize = 2;
/// The picture behind dialogs has this many times fewer pixels on each side.
const SHRINK: u32 = 2;

/// Repeats a panel of the window behind something else.
struct Copy {
    panel: Panel,
    original: WidgetState,
}

impl Copy {
    fn new(app: &App, class: &str, original: WidgetState) -> UiResult<Self> {
        Ok(Self {
            panel: widgets::painted_panel(app.sky().source(), class)?,
            original,
        })
    }

    /// Paint at the original's place as seen from a widget with its own window.
    fn paint_under(&self, widget: &WidgetState, context: &WidgetDrawContext) -> UiResult {
        let Some((x, y)) = self.original.translate_coordinates(widget, 0, 0)? else {
            return Ok(());
        };
        let area = GdkRectangle {
            x,
            y,
            ..self.original.allocation()
        };
        widgets::paint_panel(&self.panel, area, context)
    }
}

/// Repeat the gradient and then these panels behind a scrolled page.
pub fn show_through(
    app: &App,
    scroll: &ScrolledWindow,
    panels: Vec<(&str, WidgetState)>,
) -> UiResult {
    let Some(viewport) = scroll.viewport() else {
        return Ok(());
    };
    let copies = panels
        .into_iter()
        .map(|(class, original)| Copy::new(app, class, original))
        .collect::<UiResult<Vec<_>>>()?;
    let app = app.clone();
    viewport.widget().connect_draw(move |draw| {
        report(sky_under(&app, &draw.widget, &draw.context));

        for copy in &copies {
            report(copy.paint_under(&draw.widget, &draw.context));
        }
        // The page itself is drawn next, above the copies.
        false
    })?;
    Ok(())
}

/// Paint the cached window gradient behind a widget inside its own native child window
/// (such as a Paned child pane), aligned to the toplevel window and skipping behind the
/// opaque guest display when requested.
pub fn show_pane(app: &App, widget: &WidgetState, avoid_display: bool) -> UiResult {
    widget.set_app_paintable(true)?;
    let app = app.clone();
    widget.connect_draw(move |draw| {
        let own_window = draw
            .context
            .target_window()
            .ok()
            .flatten()
            .map(|w| w.native_window());
        let root_window = app
            .window()
            .widget()
            .get_window()
            .map(|w| w.native_window());
        if own_window.is_some() && own_window != root_window {
            let origin = app
                .window()
                .widget()
                .translate_coordinates(&draw.widget, 0, 0)
                .ok()
                .flatten()
                .unwrap_or_default();
            let shape = avoid_display
                .then(|| app.display().shape_in(&draw.widget))
                .flatten();
            report(app.sky().paint_around(&draw.context, origin, shape));
        }
        false
    })?;
    Ok(())
}

/// Paint the gradient where the window lies as seen from a widget with its own window.
fn sky_under(app: &App, widget: &WidgetState, context: &WidgetDrawContext) -> UiResult {
    let place = app.window().widget().translate_coordinates(widget, 0, 0)?;
    app.sky().paint(context, place.unwrap_or_default())
}

/// Paint a softened picture of the window behind a dialog, renewed when the window changes size.
pub fn show_window_behind(app: &App, layer: &WidgetState) -> UiResult {
    let picture: Rc<RefCell<Option<Image>>> = Rc::default();
    let shown = picture.clone();
    layer.connect_draw(move |draw| {
        if let Some(image) = shown.borrow().as_ref() {
            report(
                image
                    .widget()
                    .draw(&draw.context)
                    .map(drop)
                    .map_err(Into::into),
            );
        }
        false
    })?;
    let app = app.clone();
    let widget = layer.clone();
    let render = Rc::new(move |area: GdkRectangle| -> UiResult {
        let image = capture(&app, area)?;
        let area = GdkRectangle {
            x: widget.allocation().x,
            y: widget.allocation().y,
            ..area
        };
        image.widget().show()?;
        image.widget().size_allocate(area)?;
        picture.replace(Some(image));
        Ok(())
    });
    let last = RefCell::new(None);
    layer.connect_size_allocate(move |area| {
        let size = (area.width, area.height);

        if last.replace(Some(size)) != Some(size) {
            report(render(*area));
        }
    })?;
    Ok(())
}

/// Draw the page below the dialogs into memory and soften it.
fn capture(app: &App, area: GdkRectangle) -> UiResult<Image> {
    let window = app.window().widget().allocation();
    // A softened picture needs few pixels, and fewer pixels open the dialog sooner.
    let small = |value: i32| (value.max(1) as u32).div_ceil(SHRINK);
    let size = PixelDimensions::new(small(window.width), small(window.height))?;
    let surface = Rc::new(RefCell::new(CpuSurface::new(size, RgbaPixel::TRANSPARENT)?));
    let whole_window =
        PixelDimensions::new(window.width.max(1) as u32, window.height.max(1) as u32)?.bounds();
    let context = WidgetDrawContext::new(surface.clone(), whole_window)
        .with_direct_surface(true)
        .with_scale(ScaleFactor::new(1, SHRINK)?)?;
    app.sky().paint(&context, (0, 0))?;

    if let Some(page) = app.main_content() {
        page.draw(&context)?;
    }
    let origin = app.overlay().widget().allocation();
    let part = PixelDimensions::new(small(area.width), small(area.height))?;
    let (left, top) = (
        origin.x.max(0) as u32 / SHRINK,
        origin.y.max(0) as u32 / SHRINK,
    );
    let whole = surface.borrow();
    let mut pixels = Vec::with_capacity(part.width() as usize * part.height() as usize);

    for y in 0..part.height() {
        for x in 0..part.width() {
            pixels.push(
                whole
                    .pixel(x + left, y + top)
                    .unwrap_or(RgbaPixel::TRANSPARENT),
            );
        }
    }
    let (width, height) = (part.width() as usize, part.height() as usize);
    fill_corners(&mut pixels, width);
    soften(&mut pixels, width, height);
    let mut picture = CpuSurface::new(part, RgbaPixel::TRANSPARENT)?;
    for (index, pixel) in pixels.into_iter().enumerate() {
        picture.set_pixel((index % width) as u32, (index / width) as u32, pixel)?;
    }
    let pixels = Arc::new(ImagePixels::new(picture, RgbProfile::Srgb));
    let shown = PixelDimensions::new(area.width.max(1) as u32, area.height.max(1) as u32)?;
    Ok(Image::new_from_scaled_pixels(pixels, shown)?)
}

/// Extend each row's first and last opaque pixel over the window's transparent corners.
/// The dialog layer is clipped to the same corners, and blends its edge with these pixels.
pub fn fill_corners(pixels: &mut [RgbaPixel], width: usize) {
    let opaque = |pixel: &RgbaPixel| pixel.alpha == u8::MAX;

    for row in pixels.chunks_mut(width.max(1)) {
        let (Some(first), Some(last)) = (row.iter().position(opaque), row.iter().rposition(opaque))
        else {
            continue;
        };
        let (left, right) = (row[first], row[last]);
        row[..first].fill(left);
        row[last + 1..].fill(right);
    }
}

/// Average each opaque pixel with its neighbours, along rows and then along columns.
pub fn soften(pixels: &mut [RgbaPixel], width: usize, height: usize) {
    let mut line = Vec::with_capacity(width.max(height));

    for y in 0..height {
        average(pixels, &mut line, y * width, 1, width);
    }
    for x in 0..width {
        average(pixels, &mut line, x, width, height);
    }
}

fn average(
    pixels: &mut [RgbaPixel],
    line: &mut Vec<RgbaPixel>,
    start: usize,
    step: usize,
    count: usize,
) {
    line.clear();
    line.extend((0..count).map(|index| pixels[start + index * step]));

    for index in 0..count {
        let near = &line[index.saturating_sub(BLUR)..(index + BLUR + 1).min(count)];
        let mean = |channel: fn(&RgbaPixel) -> u8| {
            let sum: usize = near.iter().map(|pixel| usize::from(channel(pixel))).sum();
            (sum / near.len()) as u8
        };
        pixels[start + index * step] = RgbaPixel::new(
            mean(|pixel| pixel.red),
            mean(|pixel| pixel.green),
            mean(|pixel| pixel.blue),
            mean(|pixel| pixel.alpha),
        );
    }
}
