//! Module: lightning.manager.sky
//! Purpose: Keep the window's gradient as one cached GPU-backed picture.
//! Created: 2026-12-25
//! Architecture: The style sheet defines a percentage-based scale-invariant gradient. It is
//! rasterized once at 480x300, exported once as a zero-copy DMA-BUF when the GPU supports it
//! (zero per-resize rasterization or import, hardware bilinear upscale + rounded corners), with a
//! lazy Image fallback only for CPU and offscreen draws.
use crate::{
    corners::Method,
    display::{
        direct::{self, SharedPixels, DRM_FORMAT_XBGR8888},
        picture::PIXEL_BYTES,
        Display,
    },
    widgets::{self, Panel, StyleSource, UiResult},
};
use hextk::{
    color::RgbProfile,
    geometry::{PixelDimensions, PixelRect},
    image::ImagePixels,
    scaling::ScaleFactor,
    surface::{CpuSurface, RgbaPixel},
    widget::WidgetDrawContext,
    DmabufFrame, GdkRectangle, Image,
};
use std::{
    cell::{Cell, RefCell},
    os::fd::OwnedFd,
    rc::Rc,
    sync::Arc,
};

/// Base logical canvas rasterized once at 1/4 scale (480x300 gradient texture).
const BASE_SIZE: (i32, i32) = (1920, 1200);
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

pub struct Sky {
    source: StyleSource,
    corners: Method,
    panel: RefCell<Option<Panel>>,
    base: RefCell<Option<Arc<ImagePixels>>>,
    direct_ready: Cell<bool>,
    direct: RefCell<Option<(DmabufFrame, SharedPixels, Arc<OwnedFd>)>>,
    fallback: RefCell<Option<((i32, i32), u32, Image)>>,
}

impl Sky {
    pub fn new(source: &StyleSource, corners: Method) -> Rc<Self> {
        Rc::new(Self {
            source: source.clone(),
            corners,
            panel: RefCell::default(),
            base: RefCell::default(),
            direct_ready: Cell::new(false),
            direct: RefCell::default(),
            fallback: RefCell::default(),
        })
    }

    pub fn source(&self) -> &StyleSource {
        &self.source
    }

    /// Paint the whole window's gradient with its top left corner at the given place.
    pub fn paint(&self, context: &WidgetDrawContext, origin: (i32, i32)) -> UiResult {
        self.paint_around(context, origin, None)
    }

    /// Paint the gradient unless the damaged clip is completely covered by an opaque display.
    pub fn paint_around(
        &self,
        context: &WidgetDrawContext,
        origin: (i32, i32),
        shape: Option<Shape>,
    ) -> UiResult {
        if shape.is_some_and(|shape| shape.hides(context.clip)) {
            return Ok(());
        }
        let area = self.source.window.widget().allocation();
        let size = (area.width.max(1), area.height.max(1));
        let corner = self.corners.painted_radius(&self.source.window);
        let rect = PixelRect::new(
            origin.0.into(),
            origin.1.into(),
            size.0 as u32,
            size.1 as u32,
        )?;
        if context.target_window()?.is_some() {
            if !self.direct_ready.get() {
                self.direct_ready.set(true);
                let base = self.ensure_base()?;
                self.direct.replace(self.export_direct(base.surface()));
            }
            if let Some((frame, _, _)) = self.direct.borrow().as_ref() {
                if frame.last_import_error().is_none() {
                    let r = corner as f32;
                    if r == 0.0 {
                        context.paint_dmabuf(frame, rect, true)?;
                    } else {
                        context.paint_dmabuf_rounded(frame, rect, [r; 4], true)?;
                    }
                    return Ok(());
                }
            }
        }
        let matches = self
            .fallback
            .borrow()
            .as_ref()
            .is_some_and(|(s, c, _)| (*s, *c) == (size, corner));
        if !matches {
            let whole = PixelDimensions::new(size.0 as u32, size.1 as u32)?;
            let image = Image::new_from_scaled_pixels(self.ensure_base()?, whole)?;
            if corner > 0 {
                let look = image.widget().get_style_context()?;
                look.set_screen(Some(&self.source.screen), Some(&self.source.styles));
                widgets::style(&image, "thumbnail ql-sky-rounded")?;
            }
            image.widget().show()?;
            self.fallback.replace(Some((size, corner, image)));
        }
        if let Some((_, _, image)) = self.fallback.borrow().as_ref() {
            let place = GdkRectangle {
                x: origin.0,
                y: origin.1,
                width: size.0,
                height: size.1,
            };
            let widget = image.widget();
            if widget.allocation() != place {
                widget.size_allocate(place)?;
            }
            widget.draw(context)?;
        }
        Ok(())
    }

    fn ensure_base(&self) -> UiResult<Arc<ImagePixels>> {
        if let Some(pixels) = self.base.borrow().clone() {
            return Ok(pixels);
        }
        if self.panel.borrow().is_none() {
            let panel = widgets::painted_panel(&self.source, "ql-sky")?;
            self.panel.replace(Some(panel));
        }
        let panel = self.panel.borrow();
        let panel = panel.as_ref().ok_or("No gradient panel")?;
        let whole = PixelDimensions::new(BASE_SIZE.0 as u32, BASE_SIZE.1 as u32)?;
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
            width: BASE_SIZE.0,
            height: BASE_SIZE.1,
        };
        widgets::paint_panel(panel, area, &context)?;
        let pixels = Arc::new(ImagePixels::new(surface.borrow().clone(), RgbProfile::Srgb));
        self.base.replace(Some(pixels.clone()));
        Ok(pixels)
    }

    fn export_direct(&self, surface: &CpuSurface) -> Option<(DmabufFrame, SharedPixels, Arc<OwnedFd>)> {
        if !self.source.window.dmabuf_capabilities().zero_copy_supported {
            return None;
        }
        let dims = surface.dimensions();
        let (w, h) = (dims.width(), dims.height());
        let stride = (w as usize * PIXEL_BYTES).div_ceil(256) * 256;
        let mut backing = SharedPixels::new(stride.checked_mul(h as usize)?);
        let src = surface.pixels();
        let dst = backing.as_mut_slice();
        for y in 0..h as usize {
            let row_src = &src[y * w as usize..(y + 1) * w as usize];
            let row_dst = &mut dst[y * stride..y * stride + w as usize * PIXEL_BYTES];
            for (px, out) in row_src.iter().zip(row_dst.chunks_exact_mut(PIXEL_BYTES)) {
                out[0] = px.red;
                out[1] = px.green;
                out[2] = px.blue;
                out[3] = u8::MAX;
            }
        }
        let (frame, dmabuf_fd) =
            backing.export_dmabuf_format(w, h, stride as u32, DRM_FORMAT_XBGR8888)?;
        direct::finish_cpu_write(&dmabuf_fd);
        self.source.window.try_import_dmabuf(&frame).ok()?;
        Some((frame, backing, dmabuf_fd))
    }
}

/// Draw the gradient under everything in the window, except behind the guest display.
pub fn attach(sky: &Rc<Sky>, display: &Display) -> UiResult {
    let shown = sky.clone();
    let display = display.clone();
    sky.source.window.widget().connect_draw(move |draw| {
        widgets::report(shown.paint_around(&draw.context, (0, 0), display.shape_in(&draw.widget)));
        false
    })?;
    Ok(())
}
