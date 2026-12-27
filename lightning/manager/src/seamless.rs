//! Module: lightning.manager.seamless
//! Purpose: Show shared guest applications in their own host windows and return their input.
//! Created: 2026-10-08
//! Architecture: Owns windows and unsent input only. The backend worker owns the authenticated
//! connection and answers each request with one bounded snapshot.
use crate::{
    apps::{wire, Snapshot},
    keys,
    model::Request,
    widgets::{self, interest, report, UiResult},
};
use hextk::{
    application::ApplicationRuntime,
    color::RgbProfile,
    drawing_area::DrawingArea,
    gdk_event::{GdkEventMask, GdkEventPayload, GdkEventType, GdkScrollDirection},
    geometry::{PixelDimensions, PixelRect},
    image::ImagePixels,
    surface::{CpuSurface, RgbaPixel},
    widget::{WidgetDrawContext, WidgetEventKind},
    widget_object::OwnedWidget,
    x11::{X11FocusTime, X11ResizeEdge},
    GdkRectangle, Image, Window,
};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, VecDeque},
    rc::Rc,
    sync::Arc,
};
use uuid::Uuid;

const WINDOW_SIZE: (i32, i32) = (800, 500);
const SMALLEST: i32 = 100;
const RESIZE_EDGE_PX: f64 = 6.0;
const RESIZE_CORNER_PX: f64 = 12.0;
const ALT_MODIFIER: u32 = 1 << 3;

fn logical_size(width: i32, height: i32) -> (i32, i32) {
    (
        width.clamp(SMALLEST, wire::MAX_WIDTH as i32),
        height.clamp(SMALLEST, wire::MAX_HEIGHT as i32),
    )
}

fn resize_edge(area: GdkRectangle, x: f64, y: f64) -> Option<X11ResizeEdge> {
    let w = f64::from(area.width);
    let h = f64::from(area.height);
    if w <= RESIZE_CORNER_PX * 2.0 || h <= RESIZE_CORNER_PX * 2.0 {
        return None;
    }
    let left = x < RESIZE_EDGE_PX;
    let right = x >= w - RESIZE_EDGE_PX;
    let top = y < RESIZE_EDGE_PX;
    let bottom = y >= h - RESIZE_EDGE_PX;
    let near_left = x < RESIZE_CORNER_PX;
    let near_right = x >= w - RESIZE_CORNER_PX;
    let near_top = y < RESIZE_CORNER_PX;
    let near_bottom = y >= h - RESIZE_CORNER_PX;
    match (left, right, top, bottom) {
        (true, _, true, _) => Some(X11ResizeEdge::NorthWest),
        (_, true, true, _) => Some(X11ResizeEdge::NorthEast),
        (true, _, _, true) => Some(X11ResizeEdge::SouthWest),
        (_, true, _, true) => Some(X11ResizeEdge::SouthEast),
        (true, _, _, _) if near_top => Some(X11ResizeEdge::NorthWest),
        (true, _, _, _) if near_bottom => Some(X11ResizeEdge::SouthWest),
        (_, true, _, _) if near_top => Some(X11ResizeEdge::NorthEast),
        (_, true, _, _) if near_bottom => Some(X11ResizeEdge::SouthEast),
        (_, _, true, _) if near_left => Some(X11ResizeEdge::NorthWest),
        (_, _, true, _) if near_right => Some(X11ResizeEdge::NorthEast),
        (_, _, _, true) if near_left => Some(X11ResizeEdge::SouthWest),
        (_, _, _, true) if near_right => Some(X11ResizeEdge::SouthEast),
        (true, _, _, _) => Some(X11ResizeEdge::West),
        (_, true, _, _) => Some(X11ResizeEdge::East),
        (_, _, true, _) => Some(X11ResizeEdge::North),
        (_, _, _, true) => Some(X11ResizeEdge::South),
        _ => None,
    }
}
const RGB_BYTES: usize = 3;
const COORDINATE_MAX: f64 = 65535.0;
const SHORTCUT_MODIFIERS: u32 = 1 << 2 | 1 << 3;
const POINTER_BUTTONS: std::ops::RangeInclusive<u32> = 1..=3;

#[derive(Clone)]
pub struct Seamless(Rc<Inner>);

struct Inner {
    runtime: ApplicationRuntime,
    id: Cell<Option<Uuid>>,
    snapshot: RefCell<Listed>,
    problem: RefCell<Option<String>>,
    views: RefCell<BTreeMap<u64, View>>,
    changes: RefCell<VecDeque<(String, bool)>>,
    inputs: RefCell<Vec<wire::Input>>,
}

/// The part of a snapshot that the Applications page lists.
#[derive(Clone, Debug, Default, PartialEq)]
struct Listed {
    connected: bool,
    windows: Vec<(String, String)>,
    enabled: Vec<String>,
}

pub struct Entry {
    pub application: String,
    pub title: String,
    pub shared: bool,
    pub available: bool,
}

/// One guest window shown on the host.
#[derive(Clone)]
struct View {
    window: Window,
    area: DrawingArea,
    picture: Rc<RefCell<Option<Picture>>>,
    title: Rc<RefCell<String>>,
}

struct Picture {
    pixels: Arc<ImagePixels>,
    size: (i32, i32),
    // HexTk keeps the source pixels shared when the logical size changes.
    scaled: Option<(PixelDimensions, Image)>,
}

impl Seamless {
    pub fn new(runtime: &ApplicationRuntime) -> Self {
        Self(Rc::new(Inner {
            runtime: runtime.clone(),
            id: Cell::new(None),
            snapshot: RefCell::default(),
            problem: RefCell::default(),
            views: RefCell::default(),
            changes: RefCell::default(),
            inputs: RefCell::default(),
        }))
    }

    /// Follow one machine. Its applications stay open while other pages are shown.
    pub fn open(&self, id: Uuid) {
        if self.0.id.get() != Some(id) {
            self.close();
            self.0.id.set(Some(id));
        }
    }

    pub fn close(&self) {
        self.close_views();
        self.0.id.set(None);
        self.0.snapshot.take();
        self.0.problem.take();
        self.0.changes.borrow_mut().clear();
        self.0.inputs.borrow_mut().clear();
    }

    fn close_views(&self) {
        let views = std::mem::take(&mut *self.0.views.borrow_mut());

        for view in views.into_values() {
            view.window.widget().destroy();
        }
    }

    pub fn machine(&self) -> Option<Uuid> {
        self.0.id.get()
    }

    pub fn next_request(&self) -> Option<Request> {
        self.0.id.get().map(|id| Request::Applications {
            id,
            change: self.0.changes.borrow_mut().pop_front(),
            inputs: std::mem::take(&mut *self.0.inputs.borrow_mut()),
        })
    }

    pub fn failed(&self, id: Uuid, message: &str) -> bool {
        // Keep the subscription so the page can show the error and recover
        // automatically. A reply from a previously selected VM is stale.
        if self.0.id.get() != Some(id) || self.0.problem.borrow().as_deref() == Some(message) {
            return false;
        }
        self.close_views();
        self.0.snapshot.take();
        self.0.inputs.borrow_mut().clear();
        self.0.changes.borrow_mut().clear();
        *self.0.problem.borrow_mut() = Some(message.to_owned());
        true
    }

    /// Ask the guest helper to share or stop sharing an application.
    pub fn share(&self, application: &str, shared: bool) {
        self.0
            .changes
            .borrow_mut()
            .push_back((application.to_owned(), shared));
    }

    /// Changes whenever the Applications page has to be drawn again.
    pub fn signature(&self) -> String {
        format!(
            "{:?}{:?}",
            self.0.snapshot.borrow(),
            self.0.problem.borrow()
        )
    }

    pub fn status(&self) -> String {
        if let Some(problem) = self.0.problem.borrow().as_ref() {
            return problem.clone();
        }
        if self.0.snapshot.borrow().connected {
            "Connected · choose up to four applications"
        } else {
            "Waiting for the Windows helper and application-sharing permission…"
        }
        .into()
    }

    /// Running applications, plus shared ones that currently have no window.
    pub fn entries(&self) -> Vec<Entry> {
        let listed = self.0.snapshot.borrow();
        let mut titles = BTreeMap::new();

        for (application, title) in &listed.windows {
            titles.entry(application.clone()).or_insert(title.clone());
        }
        for application in &listed.enabled {
            let name = application.rsplit('\\').next().unwrap_or(application);
            titles
                .entry(application.clone())
                .or_insert_with(|| name.to_owned());
        }
        titles
            .into_iter()
            .map(|(application, title)| {
                let shared = listed.enabled.contains(&application);
                Entry {
                    available: shared
                        || (listed.connected && listed.enabled.len() < wire::MAX_SHARED),
                    application,
                    title,
                    shared,
                }
            })
            .collect()
    }

    /// Take a snapshot. Returns true when the Applications page changed.
    pub fn update(&self, id: Uuid, data: Snapshot) -> bool {
        if self.0.id.get() != Some(id) {
            return false;
        }
        let listed = Listed {
            connected: data.connected,
            windows: data
                .windows
                .iter()
                .map(|window| (window.application.clone(), window.title.clone()))
                .collect(),
            enabled: data.enabled.iter().cloned().collect(),
        };
        let wanted: Vec<_> = data
            .windows
            .iter()
            .filter(|window| data.connected && listed.enabled.contains(&window.application))
            .take(wire::MAX_SHARED)
            .collect();
        let mut views = self.0.views.borrow_mut();
        views.retain(|id, view| {
            let keep = wanted.iter().any(|window| window.id == *id);

            if !keep {
                view.window.widget().destroy();
            }
            keep
        });

        for window in wanted {
            if !views.contains_key(&window.id) {
                match self.make_view(window) {
                    Ok(view) => drop(views.insert(window.id, view)),
                    Err(error) => report(Err(error)),
                }
            }
            if let Some(view) = views.get(&window.id) {
                view.set_title(&window.title);
            }
        }
        for frame in data.frames {
            if let Some(view) = views.get(&frame.id) {
                report(view.show(frame.width, frame.height, &frame.rgb));
            }
        }
        let recovered = self.0.problem.take().is_some();
        if recovered || *self.0.snapshot.borrow() != listed {
            *self.0.snapshot.borrow_mut() = listed;
            return true;
        }
        false
    }

    /// Queue input. Pointer moves replace each other; an overflow releases every held key.
    fn input(&self, id: u64, kind: u32, a: u32, b: u32) {
        let mut inputs = self.0.inputs.borrow_mut();

        if inputs.len() >= wire::MAX_INPUT {
            inputs.clear();
            inputs.push(wire::Input {
                id,
                kind: wire::RELEASE,
                a: 0,
                b: 0,
            });
            return;
        }
        let repeated = inputs
            .last()
            .is_some_and(|last| last.kind == wire::POINTER && last.id == id);

        if kind == wire::POINTER && repeated {
            inputs.pop();
        }
        inputs.push(wire::Input { id, kind, a, b });
    }

    fn make_view(&self, source: &wire::AppWindow) -> UiResult<View> {
        let window = Window::with_environment(&self.0.runtime.window_environment())?;
        // Show only the guest's own window borders and titlebar (no host double borders).
        window.request_decorated(false)?;
        window.set_default_size(WINDOW_SIZE.0, WINDOW_SIZE.1);
        let area = DrawingArea::new();
        window.set_child(Some(&OwnedWidget::new(area.clone())))?;
        let view = View {
            window,
            area,
            picture: Rc::default(),
            title: Rc::default(),
        };
        view.connect_draw()?;
        self.connect_input(source.id, &view)?;
        let state = self.clone();
        let application = source.application.clone();
        // Closing the host window stops sharing without closing the guest app.
        view.window
            .widget()
            .connect_specific_event(WidgetEventKind::Delete, move |_| {
                state.share(&application, false);
                true
            })?;
        view.set_title(&source.title);
        // Sync guest DPI to host monitor scale and request initial logical size.
        let (num, den) = crate::tiles::scale(&view.area.widget());
        self.input(source.id, wire::SCALE, num.clamp(1, 1000), den.clamp(1, 1000));
        self.input(
            source.id,
            wire::RESIZE,
            WINDOW_SIZE.0 as u32,
            WINDOW_SIZE.1 as u32,
        );
        Ok(view)
    }

    fn connect_input(&self, id: u64, view: &View) -> UiResult {
        let widget = view.area.widget();
        widget.set_can_focus(true)?;
        widgets::listen(
            &widget,
            &[
                GdkEventMask::POINTER_MOTION,
                GdkEventMask::BUTTON_PRESS,
                GdkEventMask::BUTTON_RELEASE,
                interest::KEY_PRESS,
                interest::KEY_RELEASE,
                interest::FOCUS_CHANGE,
                GdkEventMask::SCROLL,
            ],
        )?;
        let held = Rc::new(RefCell::new(BTreeMap::<u16, u32>::new()));
        let state = self.clone();
        let view = view.clone();
        let area = widget.clone();
        widget.connect_event(move |event| {
            match event.event.payload() {
                GdkEventPayload::Motion { pointer, .. } => {
                    if let Some((a, b)) = view.position((pointer.position.x, pointer.position.y)) {
                        state.input(id, wire::POINTER, a, b);
                    }
                }
                GdkEventPayload::Button { pointer, button } if POINTER_BUTTONS.contains(button) => {
                    if event.event.get_event_type() == GdkEventType::ButtonPress && *button == 1 {
                        let alt = pointer.state & ALT_MODIFIER != 0;
                        let edge = resize_edge(area.allocation(), pointer.position.x, pointer.position.y);
                        if alt || edge.is_some() {
                            if let Some(native) = view.window.native_adapter() {
                                let root = event.event.get_root_coords().map(|p| (p.x, p.y)).unwrap_or_default();
                                let time = X11FocusTime::timestamp(event.event.get_time())
                                    .unwrap_or_else(|_| X11FocusTime::current_time());
                                state.0.runtime.context().spawn_local(async move {
                                    let _ = if alt {
                                        native.begin_move_drag(1, root.0, root.1, time).await
                                    } else if let Some(edge) = edge {
                                        native.begin_resize_drag(edge, 1, root.0, root.1, time).await
                                    } else {
                                        Ok(())
                                    };
                                });
                                return true;
                            }
                        }
                    }
                    let position = view.position((pointer.position.x, pointer.position.y));

                    if event.event.get_event_type() == GdkEventType::ButtonRelease {
                        state.input(id, wire::BUTTON_UP, *button, 0);
                    } else if let Some((a, b)) = position {
                        let _ = area.grab_focus();
                        // A click may follow a resize without any pointer motion.
                        state.input(id, wire::POINTER, a, b);
                        state.input(id, wire::BUTTON_DOWN, *button, 0);
                    }
                }
                GdkEventPayload::Scroll { direction, .. } => {
                    let down = u32::from(*direction == GdkScrollDirection::Down);

                    if matches!(direction, GdkScrollDirection::Up | GdkScrollDirection::Down) {
                        state.input(id, wire::WHEEL, down, 1);
                    }
                }
                GdkEventPayload::Key {
                    state: modifiers,
                    keyval,
                    hardware_keycode,
                    ..
                } => {
                    if event.event.get_event_type() == GdkEventType::KeyRelease {
                        if let Some(code) = held.borrow_mut().remove(hardware_keycode) {
                            state.input(id, wire::KEY_UP, code, 0);
                        }
                        return true;
                    }
                    let shortcut = modifiers & SHORTCUT_MODIFIERS != 0;
                    let text = hextk::keysym::keyval_to_unicode(*keyval);
                    let code = keys::windows_key(*keyval).or_else(|| {
                        text.filter(|text| shortcut && text.is_ascii_alphanumeric())
                            .map(|text| text.to_ascii_uppercase() as u32)
                    });

                    if let Some(code) = code {
                        held.borrow_mut().insert(*hardware_keycode, code);
                        state.input(id, wire::KEY_DOWN, code, 0);
                    } else if let Some(text) = text {
                        state.input(id, wire::TEXT, text as u32, 0);
                    }
                }
                GdkEventPayload::Focus { in_: false } => {
                    held.borrow_mut().clear();
                    state.input(id, wire::RELEASE, 0, 0);
                    return false;
                }
                _ => return false,
            }
            true
        })?;
        let state = self.clone();
        let last = Cell::new(WINDOW_SIZE);
        let last_scale = Cell::new(crate::tiles::scale(&widget));
        let weak = widget.downgrade();
        widget.connect_size_allocate(move |area| {
            let Some(widget) = weak.upgrade() else { return };
            if area.width <= 0 || area.height <= 0 { return }
            let scale = crate::tiles::scale(&widget);
            if last_scale.replace(scale) != scale {
                state.input(id, wire::SCALE, scale.0.clamp(1, 1000), scale.1.clamp(1, 1000));
            }
            let size = logical_size(area.width, area.height);

            if last.replace(size) != size {
                state.input(id, wire::RESIZE, size.0 as u32, size.1 as u32);
            }
        })?;
        Ok(())
    }
}

impl View {
    fn set_title(&self, title: &str) {
        if *self.title.borrow() == title {
            return;
        }
        *self.title.borrow_mut() = title.to_owned();
        let title = format!("{title} · Qemu");
        report(self.window.set_title(Some(&title)).map_err(Into::into));
    }

    fn show(&self, width: u32, height: u32, rgb: &[u8]) -> UiResult {
        let frame = Picture::decode(width, height, rgb)?;
        let first = self.picture.replace(Some(frame)).is_none();
        if first {
            if let Err(error) = self.window.widget().show_all() {
                self.picture.take();
                return Err(error.into());
            }
        }
        self.area.widget().queue_draw()?;
        Ok(())
    }

    fn connect_draw(&self) -> UiResult {
        let picture = self.picture.clone();
        self.area.widget().connect_draw(move |draw| {
            if let Some(picture) = picture.borrow_mut().as_mut() {
                report(picture.paint(draw.widget.allocation(), &draw.context));
            }
            true
        })?;
        Ok(())
    }

    fn position(&self, position: (f64, f64)) -> Option<(u32, u32)> {
        let area = self.area.widget().allocation();
        let size = self.picture.borrow().as_ref()?.size;
        map_pointer((area.width, area.height), size, position)
    }
}

impl Picture {
    fn decode(width: u32, height: u32, rgb: &[u8]) -> UiResult<Self> {
        if wire::pixel_bytes(width, height)? != rgb.len() {
            return Err(wire::invalid().into());
        }
        let size = PixelDimensions::new(width, height)?;
        let mut surface = CpuSurface::new(size, RgbaPixel::TRANSPARENT)?;
        for (y, row) in rgb.chunks_exact(width as usize * RGB_BYTES).enumerate() {
            for (x, pixel) in row.chunks_exact(RGB_BYTES).enumerate() {
                surface.set_pixel(
                    x as u32,
                    y as u32,
                    RgbaPixel::new(pixel[0], pixel[1], pixel[2], u8::MAX),
                )?;
            }
        }
        Ok(Self {
            pixels: Arc::new(ImagePixels::new(surface, RgbProfile::Srgb)),
            size: (width as i32, height as i32),
            scaled: None,
        })
    }

    fn paint(&mut self, area: GdkRectangle, context: &WidgetDrawContext) -> UiResult {
        if area.width <= 0 || area.height <= 0 {
            return Ok(());
        }
        let mut placed = fit((area.width, area.height), self.size);
        // HexTk uses window coordinates here, including the titlebar offset.
        placed.x += area.x;
        placed.y += area.y;
        if placed != area {
            let bounds = PixelRect::new(
                area.x.into(),
                area.y.into(),
                area.width as u32,
                area.height as u32,
            )?;
            context.fill(
                bounds,
                hextk::theme::current_theme()
                    .palette
                    .surfaces
                    .window
                    .pixel(),
            )?;
        }
        let size = PixelDimensions::new(placed.width as u32, placed.height as u32)?;
        if self.scaled.as_ref().map(|(current, _)| *current) != Some(size) {
            // A bigger allocation alone only centres an unscaled image.
            let image = Image::new_from_scaled_pixels(self.pixels.clone(), size)?;
            image.widget().show()?;
            self.scaled = Some((size, image));
        }
        if let Some((_, image)) = &self.scaled {
            let widget = image.widget();
            if widget.allocation() != placed {
                widget.size_allocate(placed)?;
            }
            widget.draw_checked(context)?;
        }
        Ok(())
    }
}

/// The largest centred rectangle with the picture's shape.
fn fit(view: (i32, i32), picture: (i32, i32)) -> GdkRectangle {
    let scale =
        (f64::from(view.0) / f64::from(picture.0)).min(f64::from(view.1) / f64::from(picture.1));
    let width = (f64::from(picture.0) * scale).round() as i32;
    let height = (f64::from(picture.1) * scale).round() as i32;
    GdkRectangle {
        x: (view.0 - width) / 2,
        y: (view.1 - height) / 2,
        width: width.max(1),
        height: height.max(1),
    }
}

/// Match aspect-preserving drawing and reject positions in the letterbox margins.
pub fn map_pointer(
    view: (i32, i32),
    picture: (i32, i32),
    position: (f64, f64),
) -> Option<(u32, u32)> {
    if view.0 <= 0 || view.1 <= 0 || picture.0 <= 0 || picture.1 <= 0 {
        return None;
    }
    let placed = fit(view, picture);
    let (width, height) = (f64::from(placed.width), f64::from(placed.height));
    let x = position.0 - f64::from(placed.x);
    let y = position.1 - f64::from(placed.y);

    if !(0.0..width).contains(&x) || !(0.0..height).contains(&y) {
        return None;
    }
    Some((
        (x / width * COORDINATE_MAX) as u32,
        (y / height * COORDINATE_MAX) as u32,
    ))
}

/// Exercise the real desktop compositor without connecting to a VM. Both sizes
/// have a bright perimeter so clipping, stale bands and missing edges are visible.
pub fn smoke(runtime: &ApplicationRuntime) -> UiResult {
    let sharing = Seamless::new(runtime);
    let view = sharing.make_view(&wire::AppWindow {
        id: 1,
        application: "test".into(),
        title: "Sharing test".into(),
    })?;
    let main = runtime.main_loop();
    let quit = main.clone();
    view.window
        .widget()
        .connect_specific_event(WidgetEventKind::Delete, move |_| {
            quit.main_quit();
            true
        })?;
    let draw = move |w: u32, h: u32| {
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                let edge = x.min(w - 1 - x).min(y.min(h - 1 - y)) < 6;
                let color = if edge {
                    [247, 186, 47]
                } else {
                    [
                        [43, 103, 170],
                        [76, 198, 181],
                        [198, 69, 119],
                        [133, 89, 180],
                    ][(2 * x / w + 2 * (2 * y / h)) as usize]
                };
                rgb.extend_from_slice(&color);
            }
        }
        view.show(w, h, &rgb)
    };
    draw(640, 360)?;
    let quit = main.clone();
    let mut pass = 0;
    main.timeout_add(5000, move || {
        pass += 1;
        if pass == 4 {
            quit.main_quit();
            return false;
        }
        report(if pass % 2 == 1 {
            draw(360, 560)
        } else {
            draw(640, 360)
        });
        true
    })?;
    main.main()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_uses_logical_size_and_edge_detection_maps_corners_and_borders() {
        assert_eq!(logical_size(1280, 800), (1280, 800));
        assert_eq!(logical_size(50, 50), (100, 100));
        let area = GdkRectangle { x: 0, y: 0, width: 800, height: 500 };
        assert_eq!(resize_edge(area, 2.0, 2.0), Some(X11ResizeEdge::NorthWest));
        assert_eq!(resize_edge(area, 798.0, 498.0), Some(X11ResizeEdge::SouthEast));
        assert_eq!(resize_edge(area, 400.0, 2.0), Some(X11ResizeEdge::North));
        assert_eq!(resize_edge(area, 400.0, 250.0), None);
    }

    #[test]
    fn scaled_content_covers_client_and_preserves_native_frame() {
        let size = PixelDimensions::new(36, 36).unwrap();
        let border = RgbaPixel::new(31, 40, 97, 255);
        let surface = Rc::new(RefCell::new(CpuSurface::new(size, border).unwrap()));
        let context = WidgetDrawContext::new(surface.clone(), size.bounds());
        let color = RgbaPixel::new(236, 83, 12, 255);
        let mut picture = Picture::decode(4, 2, &[236, 83, 12].repeat(8)).unwrap();
        for (width, height) in [(32, 16), (2, 1), (28, 14)] {
            let area = GdkRectangle {
                x: 2,
                y: 17,
                width,
                height,
            };
            surface.borrow_mut().fill_rect(size.bounds(), border);
            picture.paint(area, &context).unwrap();
            for y in 0..36 {
                for x in 0..36 {
                    let client = (2..2 + width).contains(&x) && (17..17 + height).contains(&y);
                    assert_eq!(
                        surface.borrow().pixel(x as u32, y as u32).unwrap(),
                        if client { color } else { border },
                        "{x}, {y} in {area:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn partial_redraw_and_pointer_match_letterbox_after_resize() {
        let dimensions = PixelDimensions::new(13, 11).unwrap();
        let before = RgbaPixel::new(5, 6, 7, 255);
        let surface = Rc::new(RefCell::new(CpuSurface::new(dimensions, before).unwrap()));
        let context = WidgetDrawContext::new(surface.clone(), PixelRect::new(8, 0, 5, 11).unwrap());
        let mut picture = Picture::decode(3, 2, &[211, 15, 32].repeat(6)).unwrap();
        picture
            .paint(
                GdkRectangle {
                    x: 0,
                    y: 0,
                    width: 13,
                    height: 11,
                },
                &context,
            )
            .unwrap();
        for y in 0..11 {
            for x in 0..13 {
                let pixel = surface.borrow().pixel(x, y).unwrap();
                let mapped = map_pointer((13, 11), picture.size, (x.into(), y.into()));
                if x < 8 {
                    assert_eq!(pixel, before);
                } else if mapped.is_some() {
                    assert_eq!(pixel, RgbaPixel::new(211, 15, 32, 255));
                } else {
                    assert_eq!(
                        pixel,
                        hextk::theme::current_theme()
                            .palette
                            .surfaces
                            .window
                            .pixel()
                    );
                }
            }
        }
    }

    #[test]
    fn gpu_scene_uses_full_scaled_image_at_client_origin() {
        use hextk::gpu::{GpuDrawList, GpuDrawOp, QuadPixels};
        let dimensions = PixelDimensions::new(100, 86).unwrap();
        let surface = Rc::new(RefCell::new(
            CpuSurface::new(dimensions, RgbaPixel::TRANSPARENT).unwrap(),
        ));
        let list = Rc::new(RefCell::new(GpuDrawList::new(100, 86, dimensions.bounds())));
        let context = WidgetDrawContext::new(surface, dimensions.bounds())
            .with_direct_surface(true)
            .with_gpu_list(list.clone());
        let mut picture = Picture::decode(3, 2, &[72, 130, 196].repeat(6)).unwrap();
        picture
            .paint(
                GdkRectangle {
                    x: 2,
                    y: 20,
                    width: 96,
                    height: 64,
                },
                &context,
            )
            .unwrap();
        let ops = list.borrow();
        let [GpuDrawOp::ImageQuad {
            rect,
            pixels: QuadPixels::Owned(pixels),
            ..
        }] = &ops.ops[..]
        else {
            panic!("expected one scaled HexTk image quad");
        };
        assert_eq!(*rect, PixelRect::new(2, 20, 96, 64).unwrap());
        assert_eq!(pixels.len(), 96 * 64);
        assert!(pixels
            .iter()
            .all(|p| *p == RgbaPixel::new(72, 130, 196, 255)));
    }

    #[test]
    fn sharing_error_survives_redraw_until_its_vm_recovers() {
        let sharing = Seamless::new(&ApplicationRuntime::default());
        let id = Uuid::new_v4();
        sharing.open(id);
        assert!(!sharing.failed(Uuid::new_v4(), "obsolete"));
        assert!(sharing.failed(id, "busy"));
        sharing.open(id);
        assert_eq!(sharing.status(), "busy");
        assert!(!sharing.failed(id, "busy"));
        assert!(sharing.next_request().is_some());
        assert!(sharing.update(
            id,
            Snapshot {
                connected: false,
                windows: vec![],
                enabled: vec![],
                frames: vec![],
            }
        ));
        assert_ne!(sharing.status(), "busy");
        sharing.close();
    }

    #[test]
    fn native_window_waits_for_complete_frame_and_retains_last_good_frame() {
        let runtime = ApplicationRuntime::default();
        let sharing = Seamless::new(&runtime);
        let source = wire::AppWindow {
            id: 1,
            application: "fixture.exe".into(),
            title: "Fixture".into(),
        };
        let view = sharing.make_view(&source).unwrap();
        assert!(!view.window.get_decorated());
        assert!(!view.window.snapshot().client_decorations_requested());
        assert!(!view.window.widget().is_visible());
        assert!(view.show(2, 2, &[0; 11]).is_err());
        assert!(!view.window.widget().is_visible());
        view.show(2, 2, &[123; 12]).unwrap();
        assert!(view.window.widget().is_visible());
        assert!(view.show(0, 2, &[]).is_err());
        assert_eq!(
            view.picture
                .borrow()
                .as_ref()
                .unwrap()
                .pixels
                .surface()
                .pixel(0, 0)
                .unwrap()
                .red,
            123
        );
        view.window.widget().destroy();
    }
}
