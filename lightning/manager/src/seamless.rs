//! Module: lightning.manager.seamless
//! Purpose: Show shared guest applications in their own host windows and return their input.
//! Created: 2026-10-08
//! Architecture: Owns windows and unsent input only. The backend worker owns the authenticated
//! connection and answers each request with one bounded snapshot.
use crate::{
    apps::{wire, Live, Snapshot, Update},
    display::{
        direct::{self, SharedPixels},
        picture::Area,
    },
    keys, shortcut,
    model::Request,
    widgets::{self, interest, report, UiResult},
};
use hextk::{
    application::ApplicationRuntime,
    color::RgbProfile,
    gdk_desktop::{GdkCursor, GdkCursorTheme},
    gdk_event::{GdkEventMask, GdkEventPayload, GdkEventPoint, GdkEventType, GdkScrollDirection},
    geometry::{PixelDimensions, PixelRect},
    image::ImagePixels,
    surface::{CpuSurface, RgbaPixel},
    widget::{WidgetDrawContext, WidgetEventKind},
    widget_object::OwnedWidget,
    x11::{X11FocusTime, X11ResizeEdge},
    DmabufFrame, DmabufSurface, GdkRectangle, Image, Window,
};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, VecDeque},
    os::fd::OwnedFd,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

const SCROLL_PAUSE: Duration = Duration::from_millis(160);
const MAX_WHEEL_STEPS: u32 = 10;
use uuid::Uuid;

const WINDOW_SIZE: (i32, i32) = (800, 500);
const SMALLEST: i32 = 100;
const RESIZE_EDGE_PX: f64 = 7.0;
const RESIZE_CORNER_PX: f64 = 16.0;
const SHARED_CORNER_RADIUS: f32 = 8.0;
const RESIZE_PACE: Duration = Duration::from_millis(40);
const ALT_MODIFIER: u32 = 1 << 3;

fn app_slug(application: &str) -> String {
    let name = application.rsplit(['/', '\\']).next().unwrap_or_default();
    let stem = name.rsplit_once('.').map_or(name, |(base, _)| base);
    let mut slug: String = stem
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(64)
        .collect();
    slug.make_ascii_lowercase();
    if slug.is_empty() {
        slug.push_str("application");
    }
    slug
}

/// Stable per-application desktop identity so Hexface/Wayland taskbars group
/// windows by guest app and resolve the matching `.desktop` icon cleanly.
fn desktop_id(application: &str) -> String {
    format!("org.qemulightning.Shared.{}", app_slug(application))
}

fn display_app_name(application: &str) -> String {
    let name = application.rsplit(['/', '\\']).next().unwrap_or_default();
    let stem = name.rsplit_once('.').map_or(name, |(base, _)| base);
    let mut chars = stem.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => "Shared application".into(),
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let (mut s1, mut s2) = (1u32, 0u32);
    for &b in bytes {
        s1 = (s1 + u32::from(b)) % MOD;
        s2 = (s2 + s1) % MOD;
    }
    (s2 << 16) | s1
}

/// Encode straight RGBA pixels as a minimal uncompressed PNG (used for 48x48
/// guest taskbar icons without adding external image-encoding dependencies).
fn encode_png_rgba(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let row_bytes = usize::try_from(width).ok()?.checked_mul(4)?;
    let expected = row_bytes.checked_mul(usize::try_from(height).ok()?)?;
    if width == 0 || height == 0 || rgba.len() != expected {
        return None;
    }
    let mut raw = Vec::with_capacity(height as usize * (row_bytes + 1));
    for row in rgba.chunks_exact(row_bytes) {
        raw.push(0); // filter type: None
        raw.extend_from_slice(row);
    }
    let mut zlib = Vec::with_capacity(raw.len() + 32);
    zlib.extend_from_slice(&[0x78, 0x01]); // zlib header (no compression)
    let mut offset = 0;
    while offset < raw.len() {
        let len = (raw.len() - offset).min(65535);
        let last = u8::from(offset + len == raw.len());
        zlib.push(last);
        zlib.extend_from_slice(&(len as u16).to_le_bytes());
        zlib.extend_from_slice(&(!(len as u16)).to_le_bytes());
        zlib.extend_from_slice(&raw[offset..offset + len]);
        offset += len;
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let crc = crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }

    let mut png = Vec::with_capacity(zlib.len() + 64);
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // color type: RGBA
    push_chunk(&mut png, b"IHDR", &ihdr);
    push_chunk(&mut png, b"IDAT", &zlib);
    push_chunk(&mut png, b"IEND", &[]);
    Some(png)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

fn install_desktop_entry(
    app_id: &str,
    display_name: &str,
    width: u32,
    height: u32,
    rgba: &[u8],
    is_fallback: bool,
    data_home: &Path,
) -> std::io::Result<()> {
    let Some(png) = encode_png_rgba(width, height, rgba) else {
        return Ok(());
    };
    let icon_file = if is_fallback {
        format!("{app_id}-fallback.png")
    } else {
        format!("{app_id}.png")
    };
    let icon_path = data_home
        .join("icons/hicolor/48x48/apps")
        .join(icon_file);
    let icon_changed = std::fs::read(&icon_path).map_or(true, |old| old != png);
    if icon_changed {
        write_atomic(&icon_path, &png)?;
    }
    let clean_name: String = display_name
        .chars()
        .filter(|c| !matches!(c, '\r' | '\n'))
        .collect();
    let desktop_path = data_home
        .join("applications")
        .join(format!("{app_id}.desktop"));
    let body = format!(
        "[Desktop Entry]\nVersion=1.0\nType=Application\nName={clean_name}\nExec=qemu-lightning\nIcon={}\nStartupWMClass={app_id}\nStartupNotify=false\nNoDisplay=true\n",
        icon_path.display()
    );
    if icon_changed || std::fs::read(&desktop_path).map_or(true, |old| old != body.as_bytes()) {
        write_atomic(&desktop_path, body.as_bytes())?;
    }
    Ok(())
}

fn user_data_home() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
}

fn icon_image_pixels(icon: Option<&wire::AppIcon>) -> Option<Arc<ImagePixels>> {
    if let Some(icon) = icon {
        let dims = PixelDimensions::new(icon.width, icon.height).ok()?;
        let pixels: Vec<RgbaPixel> = icon
            .rgba
            .chunks_exact(4)
            .map(|c| RgbaPixel::new(c[0], c[1], c[2], c[3]))
            .collect();
        let surface = CpuSurface::from_pixels(dims, pixels).ok()?;
        return Some(Arc::new(ImagePixels::new(surface, RgbProfile::Srgb)));
    }
    crate::icons::application().ok()?.pop()
}

fn ensure_desktop_icon(application: &str, icon: Option<&wire::AppIcon>) {
    if cfg!(test) {
        return;
    }
    let Some(data_home) = user_data_home() else { return };
    let app_id = desktop_id(application);
    let name = display_app_name(application);
    if let Some(icon) = icon {
        let _ = install_desktop_entry(
            &app_id,
            &name,
            icon.width,
            icon.height,
            &icon.rgba,
            false,
            &data_home,
        );
        return;
    }
    if let Some(fallback) = icon_image_pixels(None) {
        let surface = fallback.surface();
        let dims = surface.dimensions();
        let mut rgba = Vec::with_capacity(surface.pixels().len() * 4);
        for p in surface.pixels() {
            rgba.extend_from_slice(&[p.red, p.green, p.blue, p.alpha]);
        }
        let _ = install_desktop_entry(
            &app_id,
            &name,
            dims.width(),
            dims.height(),
            &rgba,
            true,
            &data_home,
        );
    }
}

fn logical_size(width: i32, height: i32) -> (i32, i32) {
    (
        width.clamp(SMALLEST, wire::MAX_WIDTH as i32),
        height.clamp(SMALLEST, wire::MAX_HEIGHT as i32),
    )
}

/// Uniformly fit a requested logical resize inside the guest monitor's usable logical work area
/// so high-DPI guests (e.g. 150%-175% on 1920x1080) never clamp one axis independently.
fn proportional_guest_size(
    size: (i32, i32),
    scan_size: Option<(u32, u32)>,
    dpi: Option<u32>,
) -> (u32, u32) {
    let (w, h) = (size.0.max(SMALLEST) as u32, size.1.max(SMALLEST) as u32);
    let (Some((sw, sh)), Some(dpi)) = (scan_size, dpi.filter(|&d| d >= 96)) else {
        return (w, h);
    };
    let dpi = dpi.min(768);
    let max_w = (sw.saturating_mul(96) / dpi).max(SMALLEST as u32);
    let max_h = (sh.saturating_mul(96) / dpi)
        .saturating_sub(48)
        .max(SMALLEST as u32);
    if w <= max_w && h <= max_h {
        return (w, h);
    }
    let scale = (f64::from(max_w) / f64::from(w)).min(f64::from(max_h) / f64::from(h));
    let fw = ((f64::from(w) * scale).round() as u32).clamp(SMALLEST as u32, max_w);
    let fh = ((f64::from(h) * scale).round() as u32).clamp(SMALLEST as u32, max_h);
    (fw, fh)
}

fn apply_shared_corner_style(window: &Window) -> UiResult {
    static SHEET: std::sync::OnceLock<Arc<hextk::css::CssStylesheet>> =
        std::sync::OnceLock::new();
    let sheet = SHEET.get_or_init(|| {
        let provider = hextk::css::CssProvider::new();
        let _ = provider.load_from_data("* { border-radius: 8px; }", 800);
        provider.stylesheet()
    });
    window.widget().get_style_context()?.add_provider(sheet.clone());
    Ok(())
}

fn resize_edge(area: GdkRectangle, x: f64, y: f64) -> Option<X11ResizeEdge> {
    let w = f64::from(area.width);
    let h = f64::from(area.height);
    use X11ResizeEdge::*;
    if w <= RESIZE_CORNER_PX * 2.0 || h <= RESIZE_CORNER_PX * 2.0
        || !(0.0..w).contains(&x) || !(0.0..h).contains(&y) {
        return None;
    }
    let near_x = |d| x < d || x >= w - d;
    let near_y = |d| y < d || y >= h - d;
    if !near_x(RESIZE_EDGE_PX) && !near_y(RESIZE_EDGE_PX) {
        return None;
    }
    Some(match (near_x(RESIZE_CORNER_PX), near_y(RESIZE_CORNER_PX)) {
        (true, true) if y < h / 2.0 => if x < w / 2.0 { NorthWest } else { NorthEast },
        (true, true) => if x < w / 2.0 { SouthWest } else { SouthEast },
        (true, _) => if x < w / 2.0 { West } else { East },
        _ => if y < h / 2.0 { North } else { South },
    })
}

fn resize_cursor(edge: X11ResizeEdge) -> &'static str {
    use X11ResizeEdge::*;
    match edge {
        West | East => "ew-resize",
        North | South => "ns-resize",
        NorthWest | SouthEast => "nwse-resize",
        NorthEast | SouthWest => "nesw-resize",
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
    sway_parent: Option<Window>,
    id: Cell<Option<Uuid>>,
    ensured_guest_phys: Cell<(u32, u32)>,
    snapshot: RefCell<Listed>,
    problem: RefCell<Option<String>>,
    views: RefCell<BTreeMap<u64, View>>,
    icons: RefCell<BTreeMap<String, wire::AppIcon>>,
    changes: RefCell<VecDeque<(String, bool)>>,
    inputs: RefCell<Vec<wire::Input>>,
    app: RefCell<Option<crate::app::App>>,
    listener: RefCell<Option<(Live, hextk::context::TaskId)>>,
}

/// The part of a snapshot that the Applications page lists.
#[derive(Clone, Debug, Default, PartialEq)]
struct Listed {
    connected: bool,
    can_close: bool,
    windows: Vec<(String, String)>,
    enabled: Vec<String>,
}

pub struct Entry {
    pub application: String,
    pub title: String,
    pub shared: bool,
    pub available: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct GuestGeometry {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    dpi: u32,
    direct: bool,
}

/// Persistent grow-only GPU-backed DMA-BUF for occluded/fallback RGB frames so
/// window resizing never reallocates or re-imports kernel/Vulkan buffers.
struct FallbackDmabuf {
    cap_width: u32,
    cap_height: u32,
    width: u32,
    height: u32,
    stride: usize,
    pixels: SharedPixels,
    base_frame: DmabufFrame,
    frame: DmabufFrame,
    dmabuf: Arc<OwnedFd>,
}

impl FallbackDmabuf {
    fn new(width: u32, height: u32, window: &Window) -> Option<Self> {
        if width == 0 || height == 0 || !window.dmabuf_capabilities().zero_copy_supported {
            return None;
        }
        let cap_width = width
            .max(2048)
            .div_ceil(512)
            .saturating_mul(512)
            .min(wire::MAX_WIDTH)
            .max(width);
        let cap_height = height
            .max(1280)
            .div_ceil(512)
            .saturating_mul(512)
            .min(wire::MAX_HEIGHT)
            .max(height);
        let stride = (cap_width as usize * 4).div_ceil(256) * 256;
        let pixels = SharedPixels::new(stride.checked_mul(cap_height as usize)?);
        let (base_frame, dmabuf) = pixels.export_dmabuf_format(
            cap_width,
            cap_height,
            stride as u32,
            direct::DRM_FORMAT_XBGR8888,
        )?;
        window.try_import_dmabuf(&base_frame).ok()?;
        let crop = PixelRect::new(0, 0, width, height).ok()?;
        let frame = base_frame.clone().with_crop(Some(crop));
        Some(Self {
            cap_width,
            cap_height,
            width,
            height,
            stride,
            pixels,
            base_frame,
            frame,
            dmabuf,
        })
    }

    fn invalidate(&mut self) {
        self.width = 0;
        self.height = 0;
    }

    fn resize(&mut self, width: u32, height: u32) -> bool {
        if width == 0 || height == 0 || width > self.cap_width || height > self.cap_height {
            return false;
        }
        if (self.width, self.height) != (width, height) {
            let Ok(crop) = PixelRect::new(0, 0, width, height) else {
                return false;
            };
            self.frame = self.base_frame.clone().with_crop(Some(crop));
            self.width = width;
            self.height = height;
        }
        true
    }

    fn upload_rows(&mut self, y0: u32, rows: u32, rgb: &[u8]) {
        if self.width == 0 || rows == 0 || y0.saturating_add(rows) > self.height {
            return;
        }
        let src_row = self.width as usize * RGB_BYTES;
        let dst = self.pixels.as_mut_slice();
        for (i, row) in rgb.chunks_exact(src_row).take(rows as usize).enumerate() {
            let y = y0 as usize + i;
            let out = &mut dst[y * self.stride..y * self.stride + self.width as usize * 4];
            for (src_px, dst_px) in row.chunks_exact(RGB_BYTES).zip(out.chunks_exact_mut(4)) {
                dst_px[0] = src_px[0];
                dst_px[1] = src_px[1];
                dst_px[2] = src_px[2];
                dst_px[3] = 255;
            }
        }
        direct::finish_cpu_write(&self.dmabuf);
    }
}

/// One guest window shown on the host.
#[derive(Clone)]
struct View {
    id: u64,
    window: Window,
    area: DmabufSurface,
    picture: Rc<RefCell<Option<Picture>>>,
    direct_frame: Rc<RefCell<Option<DmabufFrame>>>,
    fallback_dmabuf: Rc<RefCell<Option<FallbackDmabuf>>>,
    geometry: Rc<Cell<Option<GuestGeometry>>>,
    content_size: Rc<Cell<Option<(i32, i32)>>>,
    last_size: Rc<Cell<Option<(i32, i32)>>>,
    maximized: Rc<Cell<bool>>,
    guest_maximized: Rc<Cell<bool>>,
    minimized: Rc<Cell<bool>>,
    focused: Rc<Cell<bool>>,
    painted: Rc<Cell<bool>>,
    dialog: bool,
    owner: u64,
    application: String,
    cursor: Rc<Cell<Option<&'static str>>>,
    title: Rc<RefCell<String>>,
    work_area: Option<(f64, f64)>,
    sway: Option<Arc<SwayWindow>>,
}

fn focus_group_root(id: u64, views: &BTreeMap<u64, View>) -> u64 {
    let Some(mut cur) = views.get(&id) else {
        return id;
    };
    let mut root = id;
    for _ in 0..8 {
        if cur.owner == 0 || cur.owner == root {
            break;
        }
        let Some(parent) = views
            .get(&cur.owner)
            .filter(|p| p.application == cur.application)
        else {
            break;
        };
        root = parent.id;
        cur = parent;
    }
    root
}

fn group_is_focused(id: u64, views: &BTreeMap<u64, View>) -> bool {
    let root = focus_group_root(id, views);
    views
        .values()
        .any(|v| v.focused.get() && !v.minimized.get() && focus_group_root(v.id, views) == root)
}

fn should_render_view(view: &View, views: &BTreeMap<u64, View>) -> bool {
    !view.minimized.get() && (!view.painted.get() || group_is_focused(view.id, views))
}

#[derive(Clone, Copy)]
struct CaptionPress {
    start: (i32, i32),
    root: (f64, f64),
    time: X11FocusTime,
    guest: (u32, u32),
}

// Preserve ordinary clicks on guest tabs. Leave the right-hand caption buttons to Windows.
fn caption_hit(size: (i32, i32), guest: (u32, u32)) -> bool {
    let x = f64::from(guest.0) * f64::from(size.0) / COORDINATE_MAX;
    let y = f64::from(guest.1) * f64::from(size.1) / COORDINATE_MAX;
    y < 40.0 && x < f64::from(size.0 - 138.min(size.0 / 3))
}

struct Picture {
    rgb: Vec<u8>,
    width: usize,
    scaled: Option<(PixelDimensions, PixelDimensions, u32, bool, Image)>,
}

fn manual_sway_placement(backend: Option<hextk::DisplayBackend>, socket: bool, desktop: &str) -> bool {
    socket
        && backend == Some(hextk::DisplayBackend::Wayland)
        && (desktop.is_empty()
            || desktop
                .split(':')
                .any(|part| part.eq_ignore_ascii_case("sway")))
        && !desktop
            .split(':')
            .any(|part| part.eq_ignore_ascii_case("hexface"))
}

impl Seamless {
    pub fn new(runtime: &ApplicationRuntime, parent: Option<&Window>) -> Self {
        // Hexface implements xdg_toplevel maximize/restore and reserves the
        // panel itself. Only plain Sway needs manual placement. A nested Sway
        // session can inherit the outer desktop's HEXFACE_* variables.
        let sway = manual_sway_placement(
            runtime.display_manager().get_default_display().map(|d| d.backend()),
            std::env::var_os("SWAYSOCK").is_some_and(|s| !s.is_empty()),
            &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(),
        );
        Self(Rc::new(Inner {
            runtime: runtime.clone(),
            sway_parent: parent.filter(|_| sway).cloned(),
            id: Cell::new(None),
            ensured_guest_phys: Cell::new((0, 0)),
            snapshot: RefCell::default(),
            problem: RefCell::default(),
            views: RefCell::default(),
            icons: RefCell::default(),
            changes: RefCell::default(),
            inputs: RefCell::default(),
            app: RefCell::default(),
            listener: RefCell::default(),
        }))
    }

    pub fn attach(&self, app: &crate::app::App) {
        self.0.app.replace(Some(app.clone()));
    }

    pub fn clear_host_focus(&self) {
        let mut changed = false;
        for view in self.0.views.borrow().values() {
            if view.focused.replace(false) {
                changed = true;
            }
        }
        if changed {
            self.sync_focus_activity();
        }
    }

    fn set_view_focused(&self, id: u64, focused: bool) {
        let was_group_focused = {
            let views = self.0.views.borrow();
            let Some(view) = views.get(&id) else {
                return;
            };
            if view.focused.get() == focused {
                return;
            }
            let before = group_is_focused(id, &views);
            if focused {
                for (other_id, other) in views.iter() {
                    other.focused.set(*other_id == id);
                }
            } else {
                view.focused.set(false);
            }
            before
        };
        if focused {
            if let Some(app) = self.0.app.borrow().as_ref() {
                app.display().set_window_focused(false);
            }
        }
        self.sync_focus_activity();
        if focused && !was_group_focused {
            let live = self
                .0
                .app
                .borrow()
                .as_ref()
                .zip(self.machine())
                .and_then(|(app, vm)| app.display().live_dmabuf(vm));
            let views = self.0.views.borrow();
            let root = focus_group_root(id, &views);
            for view in views.values() {
                if !view.minimized.get() && focus_group_root(view.id, &views) == root {
                    if let Some((ref frame, scan_size)) = live {
                        if view.present_direct(frame, scan_size, None).unwrap_or(false) {
                            continue;
                        }
                    }
                    let _ = view.area.widget().queue_draw();
                }
            }
        }
    }

    fn sync_focus_activity(&self) {
        let (has_views, rendering, active_ids) = {
            let views = self.0.views.borrow();
            let mut active_ids = std::collections::BTreeSet::new();
            let mut rendering = false;
            for view in views.values() {
                if should_render_view(view, &views) {
                    rendering = true;
                    active_ids.insert(view.id);
                }
            }
            (!views.is_empty(), rendering, active_ids)
        };
        if let Some(state) = self
            .0
            .listener
            .borrow()
            .as_ref()
            .and_then(|(live, _)| live.upgrade())
        {
            if let Ok(mut state) = state.lock() {
                state.set_active_windows(active_ids);
            }
        }
        if let Some(app) = self.0.app.borrow().as_ref() {
            app.display().set_seamless_active(has_views);
            app.display().set_seamless_rendering(rendering);
        }
    }

    fn set_live_scanout_size(&self, size: Option<(u32, u32)>) {
        if let Some(state) = self
            .0
            .listener
            .borrow()
            .as_ref()
            .and_then(|(live, _)| live.upgrade())
        {
            if let Ok(mut state) = state.lock() {
                state.set_gpu_scanout_size(size);
            }
        }
    }

    /// Crop the VM's live zero-copy GPU DMA-BUF directly into unobstructed shared windows.
    pub fn present_gpu_scanout(
        &self,
        id: Uuid,
        frame: DmabufFrame,
        size: (u32, u32),
        damage: Option<Area>,
    ) {
        if self.machine() != Some(id) {
            return;
        }
        self.set_live_scanout_size(Some(size));
        let views = self.0.views.borrow();
        for view in views.values() {
            if should_render_view(view, &views) {
                report(view.present_direct(&frame, size, damage).map(|_| ()));
            }
        }
    }

    /// Drop direct GPU scanout references when the VM display disconnects or blanks.
    pub fn clear_gpu_scanout(&self, id: Uuid) {
        if self.machine() != Some(id) {
            return;
        }
        self.set_live_scanout_size(None);
        for view in self.0.views.borrow().values() {
            view.direct_frame.take();
        }
    }

    fn ensure_guest_area(&self, view: &View) {
        let alloc = view.area.widget().allocation();
        let (w, h) = if alloc.width > 0 && alloc.height > 0 {
            (alloc.width, alloc.height)
        } else if let Some((ww, wh)) = view.work_area {
            (ww.ceil() as i32, wh.ceil() as i32)
        } else {
            WINDOW_SIZE
        };
        self.ensure_guest_area_for(w, h, view);
    }

    fn ensure_guest_area_for(&self, logical_w: i32, logical_h: i32, view: &View) {
        let (Some(app), Some(vm)) = (self.0.app.borrow().as_ref().cloned(), self.machine()) else {
            return;
        };
        let work = view.work_area.unwrap_or((0.0, 0.0));
        let target_w = (logical_w.max(0) as u32).max(work.0.ceil().max(0.0) as u32);
        // Reserve ~48 logical px for Windows' taskbar so its work area covers the full host desktop.
        let target_h = (logical_h.max(0) as u32)
            .max(work.1.ceil().max(0.0) as u32)
            .saturating_add(48);
        let (phys_w, phys_h) = if let Some(dpi) = view
            .geometry
            .get()
            .map(|g| g.dpi)
            .filter(|&d| d >= 96)
        {
            let dpi = dpi.min(768);
            let to_phys = |logical: u32| ((logical.saturating_mul(dpi) + 48) / 96 + 1) & !1;
            (to_phys(target_w), to_phys(target_h))
        } else {
            let scale = crate::tiles::scale(&view.area.widget());
            let to_phys =
                |logical: u32| ((logical.saturating_mul(scale.0) / scale.1.max(1)) + 1) & !1;
            (to_phys(target_w), to_phys(target_h))
        };
        let prev = self.0.ensured_guest_phys.get();
        if phys_w <= prev.0 && phys_h <= prev.1 {
            return;
        }
        self.0
            .ensured_guest_phys
            .set((phys_w.max(prev.0), phys_h.max(prev.1)));
        app.display()
            .ensure_seamless_display_size(vm, phys_w, phys_h);
    }

    fn stop_listening(&self) {
        if let Some((_, task)) = self.0.listener.take() {
            self.0.runtime.context().cancel(task);
        }
    }

    pub fn listening(&self) -> bool {
        self.0.listener.borrow().as_ref().and_then(|(live, _)| live.upgrade())
            .is_some_and(|state| state.lock().is_ok_and(|s| s.connected()))
    }

    // Deliver the newest frame directly to HexTk without a manager request per frame.
    pub fn listen(&self, id: Uuid, live: Live, changed: impl Fn() + 'static) {
        if self.machine() != Some(id) || live.strong_count() == 0 {
            return;
        }
        self.stop_listening();
        if let (Some(app), Some(state)) = (self.0.app.borrow().as_ref(), live.upgrade()) {
            let scanout_size = app.display().live_dmabuf(id).map(|(_, size)| size);
            if let Ok(mut state) = state.lock() {
                state.set_gpu_scanout_size(scanout_size);
            }
        }
        let source = live.clone();
        let weak = Rc::downgrade(&self.0);
        let task = self.0.runtime.context().spawn_local(async move {
            while let Some(update) = std::future::poll_fn(|cx| {
                let Some(state) = source.upgrade() else { return std::task::Poll::Ready(None) };
                let Ok(mut state) = state.lock() else { return std::task::Poll::Ready(None) };
                state.poll_update(cx)
            }).await {
                let Some(inner) = weak.upgrade() else { break };
                let sharing = Seamless(inner);
                match update {
                    Update::Frames(frames) => sharing.show_frames(frames),
                    Update::Strips(strips) => sharing.show_strips(strips),
                    Update::List(snapshot) => {
                        if sharing.update(id, snapshot) { changed(); }
                    }
                }
            }
        });
        self.0.listener.replace(Some((live, task)));
        self.sync_focus_activity();
    }

    pub fn has_pending_input(&self) -> bool {
        !self.0.inputs.borrow().is_empty() || !self.0.changes.borrow().is_empty()
    }

    fn wake(&self) {
        if let Some(app) = self.0.app.borrow().as_ref() {
            app.flush_applications();
        }
    }

    /// Follow one machine. Its applications stay open while other pages are shown.
    pub fn open(&self, id: Uuid) {
        if self.0.id.get() != Some(id) {
            self.close();
            self.0.id.set(Some(id));
        }
    }

    pub fn close(&self) {
        self.stop_listening();
        self.close_views();
        self.0.id.set(None);
        self.0.ensured_guest_phys.set((0, 0));
        self.0.snapshot.take();
        self.0.problem.take();
        self.0.icons.borrow_mut().clear();
        self.0.changes.borrow_mut().clear();
        self.0.inputs.borrow_mut().clear();
    }

    fn close_views(&self) {
        let views = std::mem::take(&mut *self.0.views.borrow_mut());

        for view in views.into_values() {
            view.retire();
        }
        self.sync_focus_activity();
    }

    pub fn machine(&self) -> Option<Uuid> {
        self.0.id.get()
    }

    pub fn next_request(&self) -> Option<Request> {
        // Hand ownership back to the worker for connection and permission changes.
        self.stop_listening();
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
        self.0.ensured_guest_phys.set((0, 0));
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
        self.wake();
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

    /// Running applications in this session.
    pub fn entries(&self) -> Vec<Entry> {
        let listed = self.0.snapshot.borrow();
        let mut titles = BTreeMap::new();

        for (application, title) in &listed.windows {
            titles.entry(application.clone()).or_insert(title.clone());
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
        for icon in data.icons {
            if self.0.icons.borrow().get(&icon.application) == Some(&icon) {
                continue;
            }
            ensure_desktop_icon(&icon.application, Some(&icon));
            let app_key = icon.application.clone();
            self.0.icons.borrow_mut().insert(app_key.clone(), icon.clone());
            if let Some(pixels) = icon_image_pixels(Some(&icon)) {
                for view in self.0.views.borrow().values() {
                    if !view.dialog && view.application == app_key {
                        let window = view.window.clone();
                        let px = pixels.clone();
                        self.0.runtime.context().spawn_local(async move {
                            report(window.set_icon(Some(px)).await.map_err(Into::into));
                        });
                    }
                }
            }
        }
        let listed = Listed {
            connected: data.connected,
            can_close: data.can_close,
            windows: data
                .windows
                .iter()
                .filter(|window| window.owner == 0 || !data.windows.iter().any(|other|
                    other.id == window.owner && other.application == window.application))
                .map(|window| (window.application.clone(), window.title.clone()))
                .collect(),
            enabled: if data.connected { data.enabled } else { Vec::new() },
        };
        let mut wanted: Vec<_> = data
            .windows
            .iter()
            .filter(|window| data.connected && listed.enabled.contains(&window.application))
            .take(wire::MAX_SHARED)
            .collect();
        // Win32 enumerates the frontmost dialog first. Create its document
        // before the dialog so the compositor knows the owner at first map.
        wanted.sort_by_key(|window| window.owner != 0);
        let live_scanout = self
            .0
            .app
            .borrow()
            .as_ref()
            .and_then(|app| app.display().live_dmabuf(id));
        let mut views = self.0.views.borrow_mut();
        views.retain(|id, view| {
            let keep = wanted.iter().any(|window| window.id == *id
                && window.application == view.application && window.owner == view.owner);

            if !keep {
                view.retire();
            }
            keep
        });

        for window in wanted {
            if !views.contains_key(&window.id) {
                let parent = views.get(&window.owner).filter(|v| v.application == window.application);
                match self.make_view(window, parent.map(|v| &v.window)) {
                    Ok(view) => drop(views.insert(window.id, view)),
                    Err(error) => report(Err(error)),
                }
            }
            if let Some(view) = views.get(&window.id) {
                let next_geom = GuestGeometry {
                    x: window.x,
                    y: window.y,
                    width: window.width,
                    height: window.height,
                    dpi: window.dpi,
                    direct: window.direct,
                };
                let prev_geom = view.geometry.replace(Some(next_geom));
                let prev_dpi = prev_geom.map(|g| g.dpi);
                view.set_title(&window.title);
                if !window.direct {
                    view.direct_frame.take();
                }
                if !window.minimized && prev_dpi != Some(window.dpi) {
                    self.ensure_guest_area(view);
                }
                if view.minimized.replace(window.minimized) != window.minimized {
                    if let Some(native) = view.window.native_adapter() {
                        let minimize = window.minimized;
                        self.0.runtime.context().spawn_local(async move {
                            let result = if minimize { native.iconify().await } else { native.deiconify().await };
                            report(result.map_err(Into::into));
                        });
                    }
                }
                let guest_max_changed =
                    view.guest_maximized.replace(window.maximized) != window.maximized;
                if !window.minimized && guest_max_changed {
                    if view.maximized.replace(window.maximized) != window.maximized {
                        if window.maximized {
                            self.ensure_guest_area(view);
                        }
                        view.sync_maximize(&self.0.runtime);
                    } else if !window.maximized
                        && !view.window.is_fullscreen()
                        && view.window.widget().is_visible()
                    {
                        // Host initiated unmaximize and guest just finished SC_RESTORE:
                        // ensure guest window dimensions match the unmaximized host surface.
                        let rect = view.area.widget().allocation();
                        if rect.width > 0 && rect.height > 0 {
                            let size = logical_size(rect.width, rect.height);
                            let guest_size = frame_size(window.width, window.height, window.dpi);
                            let expected = proportional_guest_size(
                                size,
                                live_scanout.as_ref().map(|(_, s)| *s),
                                Some(window.dpi),
                            );
                            view.last_size.set(Some(size));
                            if (guest_size.0 as u32).abs_diff(expected.0) > 2
                                || (guest_size.1 as u32).abs_diff(expected.1) > 2
                            {
                                self.input(window.id, wire::RESIZE, expected.0, expected.1);
                            }
                        }
                    }
                }
                if let Some((ref frame, scan_size)) = live_scanout {
                    if window.direct
                        && !window.minimized
                        && should_render_view(view, &views)
                        && (!view.window.widget().is_visible()
                            || view.direct_frame.borrow().is_none()
                            || prev_geom != Some(next_geom))
                    {
                        report(view.present_direct(frame, scan_size, None).map(|_| ()));
                    }
                }
            }
        }
        drop(views);
        self.sync_focus_activity();
        if let Some((_, scan_size)) = live_scanout {
            self.set_live_scanout_size(Some(scan_size));
        }
        self.show_frames(data.frames);
        let recovered = self.0.problem.take().is_some();
        if recovered || *self.0.snapshot.borrow() != listed {
            *self.0.snapshot.borrow_mut() = listed;
            return true;
        }
        false
    }

    fn show_frames(&self, frames: Vec<wire::Frame>) {
        let views = self.0.views.borrow();
        for frame in frames {
            if let Some(view) = views.get(&frame.id) {
                let redraw = should_render_view(view, &views);
                report(view.show_frame(frame.width, frame.height, frame.dpi, frame.rgb, redraw));
            }
        }
    }

    fn show_strips(&self, strips: Vec<wire::FrameUpdate>) {
        let views = self.0.views.borrow();
        for update in strips {
            match update {
                wire::FrameUpdate::Full(frame) => {
                    if let Some(view) = views.get(&frame.id) {
                        let redraw = should_render_view(view, &views);
                        report(view.show_frame(
                            frame.width,
                            frame.height,
                            frame.dpi,
                            frame.rgb,
                            redraw,
                        ));
                    }
                }
                wire::FrameUpdate::Strip {
                    id,
                    width,
                    height,
                    dpi,
                    y,
                    rows,
                    rgb,
                } => {
                    if let Some(view) = views.get(&id) {
                        let redraw = should_render_view(view, &views);
                        report(view.show_strip_rows(width, height, dpi, y, rows, &rgb, redraw));
                    }
                }
            }
        }
    }

    fn live_scanout_size(&self) -> Option<(u32, u32)> {
        let id = self.machine()?;
        self.0
            .app
            .borrow()
            .as_ref()
            .and_then(|app| app.display().live_dmabuf(id).map(|(_, size)| size))
    }

    fn send_resize(&self, id: u64, view: &View, size: (i32, i32)) {
        let (w, h) = proportional_guest_size(
            size,
            self.live_scanout_size(),
            view.geometry.get().map(|g| g.dpi),
        );
        self.input(id, wire::RESIZE, w, h);
    }

    fn input(&self, id: u64, kind: u32, a: u32, b: u32) {
        let event = wire::Input { id, kind, a, b };
        let live = self.0.listener.borrow().as_ref().and_then(|(live, _)| live.upgrade());
        if let Some(state) = live {
            if let Ok(mut state) = state.lock() {
                state.input(event);
                return;
            }
        }
        wire::queue_input(&mut self.0.inputs.borrow_mut(), event);
        self.wake();
    }

    fn close_window(&self, id: u64, application: &str) {
        if self.0.snapshot.borrow().can_close {
            self.input(id, wire::CLOSE_WINDOW, 0, 0);
        } else {
            // The legacy helper only supports stopping a share.
            self.share(application, false);
        }
    }

    fn make_view(&self, source: &wire::AppWindow, owner: Option<&Window>) -> UiResult<View> {
        let dialog = owner.is_some();
        if !dialog && !self.0.icons.borrow().contains_key(&source.application) {
            ensure_desktop_icon(&source.application, None);
        }
        let window = Window::with_environment(&self.0.runtime.window_environment())?;
        // Show only the guest's own window borders and titlebar (no host double borders or base chrome repaint),
        // with an 8px transparent rounded corner visual matching Windows 11 floating windows.
        window.widget().set_app_paintable(true)?;
        window.request_decorated(false)?;
        apply_shared_corner_style(&window)?;
        let app_id = desktop_id(&source.application);
        window.set_wmclass(Some(&app_id), Some(&app_id))?;
        // A document is an independent task. Hexface already floats it.
        // Standalone Sway needs a parent only until the initial map.
        let temporary_parent = owner.is_none() && self.0.sway_parent.is_some();
        if let Some(parent) = owner.or_else(|| self.0.sway_parent.as_ref().filter(|_| temporary_parent)) {
            window.set_transient_for(Some(parent))?;
        }
        let sway = self.0.sway_parent.as_ref().map(|_| {
            Arc::new(SwayWindow {
                app_id,
                title: std::sync::Mutex::new(String::new()),
                restore: Default::default(),
            })
        });
        window.set_default_size(WINDOW_SIZE.0, WINDOW_SIZE.1);
        window.widget().set_size_request(SMALLEST, SMALLEST);
        let area = DmabufSurface::new();
        window.set_child(Some(&OwnedWidget::new(area.clone())))?;
        let view = View {
            id: source.id,
            window,
            area,
            picture: Rc::default(),
            direct_frame: Rc::default(),
            fallback_dmabuf: Rc::default(),
            geometry: Rc::new(Cell::new((source.width > 0 && source.height > 0).then_some(
                GuestGeometry {
                    x: source.x,
                    y: source.y,
                    width: source.width,
                    height: source.height,
                    dpi: source.dpi,
                    direct: source.direct,
                },
            ))),
            content_size: Rc::default(),
            last_size: Rc::default(),
            maximized: Rc::new(Cell::new(source.maximized)),
            guest_maximized: Rc::new(Cell::new(source.maximized)),
            minimized: Rc::default(),
            focused: Rc::default(),
            painted: Rc::default(),
            dialog,
            owner: source.owner,
            application: source.application.clone(),
            cursor: Rc::default(),
            title: Rc::default(),
            sway,
            work_area: self.0.runtime.display_manager().get_default_display()
                .map(|display| crate::start::work_area(&display)),
        };
        if let (Some(app), Some(vm)) = (self.0.app.borrow().as_ref(), self.machine()) {
            crate::display::files::connect_shared(app, vm, source.id, view.area.widget(), view.window.widget())?;
        }
        let mapped = view.clone();
        let runtime = self.0.runtime.clone();
        let state_for_map = self.clone();
        view.area.widget().connect_mapping_changed(move |_| {
            if !mapped.area.widget().get_mapped() { return; }
            // Use the parent only for initial floating placement on Sway.
            // The application must stack independently of the manager.
            if temporary_parent && mapped.window.transient_for().is_some() {
                report(mapped.window.set_transient_for(None).map_err(Into::into));
            }
            if let Some(native) = mapped.window.native_adapter() {
                let window = mapped.window.clone();
                let icon_pixels = (!dialog).then(|| {
                    let cached = state_for_map.0.icons.borrow().get(&mapped.application).cloned();
                    icon_image_pixels(cached.as_ref())
                }).flatten();
                runtime.context().spawn_local(async move {
                    report(native.set_skip_taskbar_hint(dialog).await.map_err(Into::into));
                    if !dialog {
                        report(window.set_icon(icon_pixels).await.map_err(Into::into));
                    }
                });
            }
            let _ = mapped.area.widget().grab_focus();
            if mapped.maximized.get() {
                mapped.sync_maximize(&runtime);
            }
        })?;
        {
            let shared = view.clone();
            let state = self.clone();
            let win_id = source.id;
            let sync = move || {
                if !shared.window.widget().is_destroyed() {
                    let focused = crate::start::window_has_focus(&shared.window);
                    state.set_view_focused(win_id, focused);
                }
            };
            let sync_active = sync.clone();
            view.window
                .widget()
                .connect_notify(Some("is-active"), move |_| sync_active());
            view.window
                .widget()
                .connect_notify(Some("has-toplevel-focus"), move |_| sync());
        }
        {
            // Keep host and guest maximize and focus state synchronized, and
            // re-apply maximize when leaving fullscreen.
            const FOCUSED: u32 = 1 << 7;
            let shared = view.clone();
            let runtime = self.0.runtime.clone();
            let state = self.clone();
            let win_id = source.id;
            view.window.widget().connect_specific_event(WidgetEventKind::WindowState, move |event| {
                use hextk::gdk_window::{
                    GDK_WINDOW_STATE_FULLSCREEN as FULL, GDK_WINDOW_STATE_MAXIMIZED as MAX,
                };
                if let GdkEventPayload::WindowState { changed_mask, new_window_state } = event.event.payload() {
                    if *changed_mask & FOCUSED != 0 {
                        if *new_window_state & FOCUSED != 0 {
                            state.set_view_focused(win_id, true);
                        } else {
                            let view = shared.clone();
                            let st = state.clone();
                            runtime.context().post(move || {
                                if !view.window.widget().is_destroyed()
                                    && !crate::start::window_has_focus(&view.window)
                                {
                                    st.set_view_focused(win_id, false);
                                }
                            });
                        }
                    }
                    if *changed_mask & MAX != 0 && *new_window_state & FULL == 0 {
                        let host_max = *new_window_state & MAX != 0;
                        state.on_host_maximized(win_id, &shared, &runtime, host_max);
                    }
                    if *changed_mask & FULL != 0 && *new_window_state & FULL == 0 {
                        // Let HexTk apply the new state before querying fullscreen.
                        let view = shared.clone();
                        let rt = runtime.clone();
                        runtime.context().post(move || view.sync_maximize(&rt));
                    }
                }
                false
            })?;
        }
        view.connect_draw(Rc::downgrade(&self.0))?;
        self.connect_input(source.id, source.application.clone(), &view)?;
        let state = self.clone();
        let application = source.application.clone();
        let id = source.id;
        view.window
            .widget()
            .connect_specific_event(WidgetEventKind::Delete, move |_| {
                state.close_window(id, &application);
                true
            })?;
        view.set_title(&source.title);
        self.ensure_guest_area(&view);
        Ok(view)
    }

    fn on_host_maximized(
        &self,
        win_id: u64,
        shared: &View,
        runtime: &ApplicationRuntime,
        host_max: bool,
    ) {
        if shared.maximized.replace(host_max) != host_max {
            if host_max {
                shared.set_cursor(runtime, None);
                self.ensure_guest_area(shared);
                self.input(win_id, wire::MAXIMIZE_WINDOW, 0, 0);
            } else {
                self.input(win_id, wire::RESTORE_WINDOW, 0, 0);
                let rect = shared.area.widget().allocation();
                if rect.width > 0 && rect.height > 0 && shared.window.widget().is_visible() {
                    let size = logical_size(rect.width, rect.height);
                    shared.last_size.set(Some(size));
                    self.send_resize(win_id, shared, size);
                } else {
                    shared.last_size.set(Some((0, 0)));
                }
            }
        }
    }

    fn begin_drag(&self, view: &View, edge: Option<X11ResizeEdge>, root: (f64, f64), time: X11FocusTime) -> bool {
        let Some(native) = view.window.native_adapter() else { return false };
        // Submit the compositor request during the press dispatch. A queued
        // task may first run after focus events and the button release.
        use std::{future::Future, task::{Context, Waker}};
        let mut request = Box::pin(async move {
            let result = match edge {
                Some(edge) => native.begin_resize_drag(edge, 1, root.0, root.1, time).await,
                None => native.begin_move_drag(1, root.0, root.1, time).await,
            };
            if let Err(err) = result {
                eprintln!("Shared window drag failed: {err}");
            }
        });
        if request.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_pending() {
            self.0.runtime.context().spawn_local(request);
        }
        true
    }

    fn connect_input(&self, id: u64, application: String, view: &View) -> UiResult {
        let widget = view.area.widget();
        widget.set_can_focus(true)?;
        widgets::listen(
            &widget,
            &[
                interest::ENTER_NOTIFY,
                interest::LEAVE_NOTIFY,
                GdkEventMask::POINTER_MOTION,
                GdkEventMask::BUTTON_MOTION,
                GdkEventMask::BUTTON_PRESS,
                GdkEventMask::BUTTON_RELEASE,
                interest::KEY_PRESS,
                interest::KEY_RELEASE,
                interest::FOCUS_CHANGE,
                GdkEventMask::SCROLL,
                GdkEventMask::SMOOTH_SCROLL,
            ],
        )?;
        let held = Rc::new(RefCell::new(BTreeMap::<u16, u32>::new()));
        let wheel = Cell::new(0.0_f64);
        let wheel_at = Cell::new(None::<Instant>);
        let state = self.clone();
        let last = view.last_size.clone();
        let maximized = view.maximized.clone();
        let view = view.clone();
        let view_for_alloc = view.clone();
        let area = widget.clone();
        let pending = Cell::new(None::<CaptionPress>);
        let dragging = Cell::new(false);
        // A guest press owns its drag until release, including over resize handles.
        let buttons = Rc::new(Cell::new(0u32));
        let last_pointer = Rc::new(Cell::new(None::<GdkEventPoint>));
        let drag_edge_sent = Rc::new(Cell::new(false));
        let shortcut_key = Cell::new(None);
        let disarm_drag = |state: &Seamless, area: &hextk::widget::WidgetState| {
            if let (Some(app), Some(vm)) = (state.0.app.borrow().as_ref().cloned(), state.machine()) {
                crate::display::files::set_armed_shared(
                    &app,
                    vm,
                    area.clone(),
                    false,
                    Rc::new(|| None),
                    Rc::new(|| {}),
                );
            }
        };
        widget.connect_event(move |event| {
            match event.event.payload() {
                GdkEventPayload::Crossing { pointer, .. } => {
                    if pointer.state & hextk::gdk_event::GDK_BUTTON1_MASK == 0 {
                        dragging.set(false);
                    }
                    if event.event.get_event_type() == GdkEventType::LeaveNotify
                        && buttons.get() & (1 << 1) != 0
                        && !drag_edge_sent.replace(true)
                    {
                        state.input(id, wire::DRAG_EDGE, 0, 0);
                    }
                    let edge = if event.event.get_event_type() == GdkEventType::EnterNotify
                        && buttons.get() == 0 && !dragging.get() {
                        view.edge_at(pointer.position.x, pointer.position.y)
                    } else { None };
                    view.set_cursor(&state.0.runtime, edge);
                    return false;
                }
                GdkEventPayload::Motion { pointer, .. } => {
                    let (x, y) = (pointer.position.x, pointer.position.y);
                    last_pointer.set(Some(pointer.position));
                    if pointer.state & hextk::gdk_event::GDK_BUTTON1_MASK == 0 {
                        dragging.set(false);
                    }
                    if let Some(press) = pending.get() {
                        if (x - f64::from(press.start.0)).abs().max((y - f64::from(press.start.1)).abs()) >= 3.0 {
                            pending.take();
                            dragging.set(state.begin_drag(&view, None, press.root, press.time));
                        }
                        return true;
                    }
                    if dragging.get() { return true; }
                    if buttons.get() & (1 << 1) != 0 {
                        let rect = area.allocation();
                        let outside = rect.width > 0 && rect.height > 0
                            && (x < 0.0 || y < 0.0 || x >= f64::from(rect.width) || y >= f64::from(rect.height));
                        if outside && !drag_edge_sent.replace(true) {
                            state.input(id, wire::DRAG_EDGE, 0, 0);
                            return true;
                        }
                    }
                    if buttons.get() == 0 {
                        let edge = view.edge_at(x, y);
                        view.set_cursor(&state.0.runtime, edge);
                        if edge.is_some() { return true; }
                    }
                    if let Some((a, b)) = view.pointer(x, y, buttons.get() != 0) {
                        state.input(id, wire::POINTER, a, b);
                    }
                }
                GdkEventPayload::Button { pointer, button } if POINTER_BUTTONS.contains(button) => {
                    let (x, y) = (pointer.position.x, pointer.position.y);
                    last_pointer.set(Some(pointer.position));
                    if view.minimized.get() {
                        if event.event.get_event_type() == GdkEventType::ButtonPress {
                            state.input(id, wire::RESTORE_WINDOW, 0, 0);
                        }
                        return true;
                    }
                    let mask = 1u32 << *button;
                    match event.event.get_event_type() {
                        GdkEventType::ButtonRelease => {
                            if *button == 1 {
                                drag_edge_sent.set(false);
                                disarm_drag(&state, &area);
                                if dragging.replace(false) { return true; }
                                if let Some(press) = pending.take() {
                                    state.input(id, wire::POINTER, press.guest.0, press.guest.1);
                                    state.input(id, wire::BUTTON_DOWN, 1, 0);
                                    state.input(id, wire::BUTTON_UP, 1, 0);
                                    return true;
                                }
                            }
                            if buttons.get() & mask == 0 { return true; }
                            // A fast release can arrive before the final motion.
                            if let Some((a, b)) = view.pointer(x, y, true) {
                                state.input(id, wire::POINTER, a, b);
                            }
                            buttons.set(buttons.get() & !mask);
                            state.input(id, wire::BUTTON_UP, *button, 0);
                            if buttons.get() == 0 {
                                view.set_cursor(&state.0.runtime, view.edge_at(x, y));
                            }
                            return true;
                        }
                        GdkEventType::ButtonPress => {
                            state.set_view_focused(id, true);
                        }
                        _ => return true,
                    }
                    let position = view.pointer(x, y, false);
                    if *button == 1 && buttons.get() == 0 && !view.window.is_fullscreen() {
                        pending.take();
                        dragging.set(false);
                        let alt = pointer.state & ALT_MODIFIER != 0;
                        let edge = view.edge_at(x, y);
                        let root = event.event.get_root_coords().map(|p| (p.x, p.y)).unwrap_or_default();
                        let time = X11FocusTime::timestamp(event.event.get_time())
                            .unwrap_or_else(|_| X11FocusTime::current_time());
                        if alt || edge.is_some() || position.is_none() {
                            if state.begin_drag(&view, if alt { None } else { edge }, root, time) {
                                dragging.set(true);
                                return true;
                            }
                        } else if let Some(guest) = position {
                            if view.content_size.get().is_some_and(|s| caption_hit(s, guest))
                                && view.window.native_adapter().is_some() {
                                // Wait for 3px drag movement before starting a compositor move so
                                // single clicks and double-click-to-maximize reach Windows cleanly.
                                pending.set(Some(CaptionPress { start: (x as i32, y as i32), root, time, guest }));
                                return true;
                            }
                        }
                    }
                    let _ = area.grab_focus();
                    if let Some((a, b)) = position {
                        buttons.set(buttons.get() | mask);
                        if *button == 1 {
                            drag_edge_sent.set(false);
                            if let (Some(app), Some(vm)) = (state.0.app.borrow().as_ref().cloned(), state.machine()) {
                                let pos_cell = last_pointer.clone();
                                let area_pos = area.clone();
                                let release_buttons = buttons.clone();
                                let release_edge = drag_edge_sent.clone();
                                let release_state = state.clone();
                                crate::display::files::set_armed_shared(
                                    &app,
                                    vm,
                                    area.clone(),
                                    true,
                                    Rc::new(move || {
                                        let rect = area_pos.allocation();
                                        pos_cell.get().map(|p| GdkEventPoint {
                                            x: p.x.clamp(0.0, f64::from((rect.width - 1).max(0))),
                                            y: p.y.clamp(0.0, f64::from((rect.height - 1).max(0))),
                                        })
                                    }),
                                    Rc::new(move || {
                                        release_edge.set(false);
                                        if release_buttons.replace(0) != 0 {
                                            release_state.input(id, wire::RELEASE, 0, 0);
                                        }
                                    }),
                                );
                            }
                        }
                        view.set_cursor(&state.0.runtime, None);
                        state.input(id, wire::POINTER, a, b);
                        state.input(id, wire::BUTTON_DOWN, *button, 0);
                    }
                }
                GdkEventPayload::Scroll {
                    direction, delta, ..
                } => {
                    let y = match direction {
                        GdkScrollDirection::Up => -1.0,
                        GdkScrollDirection::Down => 1.0,
                        GdkScrollDirection::Smooth => delta.y,
                        _ => 0.0,
                    };
                    if y != 0.0 {
                        let now = Instant::now();
                        let expired = wheel_at
                            .replace(Some(now))
                            .is_some_and(|last| now.duration_since(last) > SCROLL_PAUSE);
                        let mut total = if expired { 0.0 } else { wheel.get() };
                        if total * y < 0.0 {
                            total = 0.0;
                        }
                        total += y;
                        let steps = total.trunc();
                        if steps != 0.0 {
                            total -= steps;
                            let down = u32::from(steps > 0.0);
                            let count = (steps.abs() as u32).clamp(1, MAX_WHEEL_STEPS);
                            state.input(id, wire::WHEEL, down, count);
                        }
                        wheel.set(total);
                    }
                }
                GdkEventPayload::Key {
                    state: modifiers,
                    keyval,
                    hardware_keycode,
                    ..
                } => {
                    if event.event.get_event_type() == GdkEventType::KeyRelease {
                        if shortcut_key.get() == Some(*hardware_keycode) {
                            shortcut_key.set(None);
                            return true;
                        }
                        if let Some(code) = held.borrow_mut().remove(hardware_keycode) {
                            state.input(id, wire::KEY_UP, code, 0);
                        }
                        return true;
                    }
                    if shortcut_key.get() == Some(*hardware_keycode) { return true; }
                    let release = shortcut::release().matches(*modifiers, *keyval);
                    if release || shortcut::current().matches(*modifiers, *keyval) {
                        shortcut_key.set(Some(*hardware_keycode));
                        pending.take();
                        dragging.set(false);
                        buttons.set(0);
                        held.borrow_mut().clear();
                        state.input(id, wire::RELEASE, 0, 0);
                        let full = view.window.is_fullscreen();
                        if full || !release {
                            view.set_cursor(&state.0.runtime, None);
                            if let Some(native) = view.window.native_adapter() {
                                state.0.runtime.context().spawn_local(async move {
                                    let result = if full { native.unfullscreen().await }
                                        else { native.fullscreen().await };
                                    report(result.map_err(Into::into));
                                });
                            }
                        }
                        return true;
                    }
                    if *keyval == keys::value::F1 + 3 && modifiers & ALT_MODIFIER != 0 {
                        pending.take();
                        dragging.set(false);
                        held.borrow_mut().clear();
                        state.close_window(id, &application);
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
                GdkEventPayload::GrabBroken { keyboard: false, .. } => {
                    pending.take();
                    dragging.set(false);
                    drag_edge_sent.set(false);
                    disarm_drag(&state, &area);
                    view.set_cursor(&state.0.runtime, None);
                    if buttons.replace(0) != 0 {
                        held.borrow_mut().clear();
                        state.input(id, wire::RELEASE, 0, 0);
                    }
                    return false;
                }
                GdkEventPayload::Focus { in_: true } => {
                    state.set_view_focused(id, true);
                    if view.minimized.get() {
                        state.input(id, wire::RESTORE_WINDOW, 0, 0);
                    }
                    return false;
                }
                GdkEventPayload::Focus { in_: false }
                | GdkEventPayload::GrabBroken { keyboard: true, .. } => {
                    shortcut_key.set(None);
                    // Keyboard focus can move while the pointer is still grabbed.
                    // RELEASE would also drop a drag in another shared window.
                    for code in std::mem::take(&mut *held.borrow_mut()).into_values() {
                        state.input(id, wire::KEY_UP, code, 0);
                    }
                    if matches!(event.event.payload(), GdkEventPayload::Focus { in_: false }) {
                        let check_view = view.clone();
                        let check_state = state.clone();
                        state.0.runtime.context().post(move || {
                            if !check_view.window.widget().is_destroyed()
                                && !crate::start::window_has_focus(&check_view.window)
                            {
                                check_state.set_view_focused(id, false);
                            }
                        });
                    }
                    return false;
                }
                _ => return false,
            }
            true
        })?;
        let state = self.clone();
        let prev_alloc = Cell::new((0, 0));
        let last_resize_at = Rc::new(Cell::new(None::<Instant>));
        let pending_resize = Rc::new(Cell::new(None::<(i32, i32)>));
        let timer_armed = Rc::new(Cell::new(false));
        widget.connect_size_allocate(move |area| {
            if area.width <= 0 || area.height <= 0 {
                return;
            }
            if prev_alloc.replace((area.width, area.height)) == (area.width, area.height) {
                return;
            }
            let _ = view_for_alloc.area.widget().queue_draw();
            if view_for_alloc
                .work_area
                .is_none_or(|(ww, wh)| f64::from(area.width) > ww || f64::from(area.height) > wh)
            {
                state.ensure_guest_area_for(area.width, area.height, &view_for_alloc);
            }
            if maximized.get() || last.get().is_none() {
                pending_resize.set(None);
                return;
            }
            let size = logical_size(area.width, area.height);
            if last.replace(Some(size)) == Some(size) {
                return;
            }
            let now = Instant::now();
            let ready = !state.listening()
                || last_resize_at
                    .get()
                    .is_none_or(|t| now.duration_since(t) >= RESIZE_PACE);
            if ready && !timer_armed.get() {
                pending_resize.set(None);
                last_resize_at.set(Some(now));
                state.send_resize(id, &view_for_alloc, size);
            } else {
                pending_resize.set(Some(size));
                if !timer_armed.replace(true) {
                    let st = state.clone();
                    let vw = view_for_alloc.clone();
                    let mx = maximized.clone();
                    let pend = pending_resize.clone();
                    let armed = timer_armed.clone();
                    let stamp = last_resize_at.clone();
                    let _ = state.0.runtime.main_loop().timeout_add(
                        RESIZE_PACE.as_millis() as u64,
                        move || {
                            armed.set(false);
                            if !vw.window.widget().is_destroyed() && !mx.get() {
                                if let Some(target) = pend.take() {
                                    stamp.set(Some(Instant::now()));
                                    st.send_resize(id, &vw, target);
                                }
                            } else {
                                pend.set(None);
                            }
                            false
                        },
                    );
                }
            }
        })?;
        Ok(())
    }
}

// Sway exposes output and workspace rectangles in the same logical units.
// The workspace already excludes panels, even on a scaled or offset output.
type Rect = [i64; 4];

fn fit_workspace([x, y, w, h]: Rect, [left, top, width, height]: Rect) -> Rect {
    let (w, h) = (w.min(width), h.min(height));
    [x.clamp(left, left + width - w), y.clamp(top, top + height - h), w, h]
}

struct SwayWindow {
    app_id: String,
    title: std::sync::Mutex<String>,
    restore: std::sync::Mutex<Option<Rect>>,
}

impl SwayWindow {
    fn geometry(&self, tree: &serde_json::Value) -> Option<(u64, Rect, Rect)> {
        use serde_json::Value;
        fn rect(node: &Value) -> Option<Rect> {
            let r = &node["rect"];
            let (w, h) = (r["width"].as_i64()?, r["height"].as_i64()?);
            (w > 0 && h > 0).then_some([r["x"].as_i64()?, r["y"].as_i64()?, w, h])
        }
        let wanted_title = self.title.lock().unwrap().clone();
        let mut fallback = None;
        for output in tree["nodes"].as_array()? {
            for ws in output["nodes"].as_array().into_iter().flatten() {
                if ws["type"] != "workspace" { continue; }
                for node in ws["floating_nodes"].as_array().into_iter().flatten() {
                    if node["pid"] == std::process::id() && node["app_id"] == self.app_id {
                        let entry = (node["id"].as_u64()?, rect(node)?, rect(ws)?);
                        if !wanted_title.is_empty() && node["name"].as_str() == Some(wanted_title.as_str()) {
                            return Some(entry);
                        }
                        if fallback.is_none() {
                            fallback = Some(entry);
                        }
                    }
                }
            }
        }
        fallback
    }

    fn place(&self, expanded: bool) -> anyhow::Result<()> {
        use std::process::Command;
        let mut saved = self.restore.lock().unwrap();
        if saved.is_some() == expanded { return Ok(()); }
        // Initial mapping can precede the first buffer commit.
        for attempt in 0..6 {
            if attempt != 0 { std::thread::sleep(Duration::from_millis(50)); }
            let tree = Command::new("swaymsg").args(["-rt", "get_tree"]).output()?;
            anyhow::ensure!(tree.status.success(), "Cannot read Sway workspaces");
            let Some((id, old, work)) = self.geometry(&serde_json::from_slice(&tree.stdout)?) else {
                continue;
            };
            let [x, y, w, h] = saved.map_or(work, |normal| fit_workspace(normal, work));
            // Resize around the destination centre. Growing a floating window
            // around its old centre can push it onto another output.
            let center = if expanded {
                let cx = x + (w - old[2]).max(0) / 2;
                let cy = y + (h - old[3]).max(0) / 2;
                format!("move absolute position {cx} {cy}, ")
            } else {
                String::new()
            };
            let command = format!(
                "[con_id={id}] {center}resize set width {w} px height {h} px, move absolute position {x} {y}"
            );
            let status = Command::new("swaymsg").args(["-q", &command]).status()?;
            anyhow::ensure!(status.success(), "Sway rejected placement");
            *saved = expanded.then_some(old);
            return Ok(());
        }
        anyhow::bail!("Sway did not map {}", self.app_id)
    }
}

fn crop_scanout(
    frame: &DmabufFrame,
    scan_size: (u32, u32),
    geom: GuestGeometry,
) -> Option<DmabufFrame> {
    if !geom.direct || geom.width == 0 || geom.height == 0 || geom.x < 0 || geom.y < 0 {
        return None;
    }
    let base = frame.effective_crop();
    let max_w = scan_size.0.min(base.width());
    let max_h = scan_size.1.min(base.height());
    let gx = u32::try_from(geom.x).ok()?;
    let gy = u32::try_from(geom.y).ok()?;
    if gx.checked_add(geom.width)? > max_w || gy.checked_add(geom.height)? > max_h {
        return None;
    }
    let crop = PixelRect::new(
        base.x() + i64::from(geom.x),
        base.y() + i64::from(geom.y),
        geom.width,
        geom.height,
    )
    .ok()?;
    Some(frame.clone().with_crop(Some(crop)))
}

impl View {
    fn retire(&self) {
        let window = self.window.widget();
        if window.is_destroyed() { return; }
        self.picture.take();
        self.direct_frame.take();
        self.fallback_dmabuf.take();
        self.content_size.set(None);
        if self.window.display_backend() == Some(hextk::DisplayBackend::Wayland) {
            // This toplevel will never be remapped. An intermediate native
            // hide commits a null buffer, invalidating the xdg configure
            // while a final paint can still be queued. Unmap the widgets
            // locally and let unrealize destroy the configured surface once.
            let area = self.area.widget();
            area.detach_frame_clock();
            window.detach_frame_clock();
            report(area.set_mapped(false).map_err(Into::into));
            report(window.set_mapped(false).map_err(Into::into));
        }
        window.destroy();
    }

    fn edge_at(&self, x: f64, y: f64) -> Option<X11ResizeEdge> {
        if self.maximized.get() || self.window.is_maximized() || self.window.is_fullscreen() { return None; }
        resize_edge(self.area.widget().allocation(), x, y)
    }

    fn set_cursor(&self, runtime: &ApplicationRuntime, edge: Option<X11ResizeEdge>) {
        let name = edge.map(resize_cursor);
        if self.cursor.get() == name { return; }
        let Some(window) = self.area.widget().get_window() else { return };
        let current = self.cursor.clone();
        current.set(name);
        runtime.context().spawn_local(async move {
            if current.get() != name { return; }
            let cursor = name.map(|name| GdkCursor::new_from_name(
                &window.get_display(), name, &GdkCursorTheme
            )).transpose();
            match cursor {
                Ok(cursor) => report(window.set_cursor(cursor.as_ref()).await.map_err(Into::into)),
                Err(err) => report(Err(err.into())),
            }
        });
    }

    fn sync_maximize(&self, runtime: &ApplicationRuntime) {
        if !self.area.widget().get_mapped() || self.window.is_fullscreen() { return; }
        let expanded = self.maximized.get();
        if expanded { self.set_cursor(runtime, None); }
        if let Some(sway) = self.sway.clone() {
            std::thread::spawn(move || {
                if let Err(err) = sway.place(expanded) {
                    eprintln!("Shared window placement failed: {err}");
                }
            });
            return;
        }
        let Some(native) = self.window.native_adapter() else { return };
        let view = self.clone();
        runtime.context().spawn_local(async move {
            if !view.area.widget().get_mapped() || view.maximized.get() != expanded
                || view.window.is_fullscreen() { return; }
            let result = if expanded { native.maximize().await } else { native.unmaximize().await };
            if let Err(error) = result {
                eprintln!("Shared window maximize failed: {error}");
            }
        });
    }

    fn set_title(&self, title: &str) {
        if *self.title.borrow() == title {
            return;
        }
        *self.title.borrow_mut() = title.to_owned();
        let full = format!("{title} · Qemu");
        if let Some(sway) = &self.sway {
            *sway.title.lock().unwrap() = full.clone();
        }
        report(self.window.set_title(Some(&full)).map_err(Into::into));
    }

    fn ensure_visible(&self, size: (i32, i32)) -> UiResult<bool> {
        if self.window.widget().is_visible() {
            return Ok(false);
        }
        let (w, h) = initial_size(size, self.work_area);
        self.last_size.set(Some(if self.maximized.get() { (w, h) } else { size }));
        self.window.set_default_size(w, h);
        self.window.widget().show_all()?;
        Ok(true)
    }

    /// Present the guest window directly from the VM's zero-copy GPU DMA-BUF scanout.
    fn present_direct(
        &self,
        scanout: &DmabufFrame,
        scan_size: (u32, u32),
        damage: Option<Area>,
    ) -> UiResult<bool> {
        let Some(geom) = self.geometry.get() else {
            return Ok(false);
        };
        let Some(cropped) = crop_scanout(scanout, scan_size, geom) else {
            return Ok(false);
        };
        let size = frame_size(geom.width, geom.height, geom.dpi);
        if self.content_size.get() != Some(size)
            && std::env::var_os("QL_TRACE_WINDOW_SIZE").is_some()
        {
            let r = self.area.widget().allocation();
            eprintln!(
                "Shared window (GPU direct): {}x{} at {} DPI, host {}x{} logical",
                geom.width, geom.height, geom.dpi, r.width, r.height
            );
        }
        self.content_size.set(Some(size));
        let first_show = self.ensure_visible(size)?;
        let next_crop = cropped.effective_crop();
        let (crop_changed, buffer_changed) = match self.direct_frame.borrow().as_ref() {
            Some(old) => (
                first_show || old.effective_crop() != next_crop,
                old.buffer_id() != cropped.buffer_id(),
            ),
            None => (true, true),
        };
        self.direct_frame.replace(Some(cropped));
        if let Some(fb) = self.fallback_dmabuf.borrow_mut().as_mut() {
            fb.invalidate();
        }
        self.picture.take();
        if crop_changed || (damage.is_none() && buffer_changed) {
            self.area.widget().queue_draw()?;
        } else if let Some(dmg) = damage {
            let (wx0, wy0) = (geom.x as u32, geom.y as u32);
            let (wx1, wy1) = (wx0 + geom.width, wy0 + geom.height);
            let ix0 = dmg.x.max(wx0);
            let iy0 = dmg.y.max(wy0);
            let ix1 = dmg.x.saturating_add(dmg.width).min(wx1);
            let iy1 = dmg.y.saturating_add(dmg.height).min(wy1);
            if ix1 <= ix0 || iy1 <= iy0 {
                return Ok(true);
            }
            let alloc = self.area.widget().allocation();
            if alloc.width > 1 && alloc.height > 1 {
                let lx0 = (((ix0 - wx0) as u64 * alloc.width as u64) / geom.width as u64)
                    .saturating_sub(1) as i32;
                let ly0 = (((iy0 - wy0) as u64 * alloc.height as u64) / geom.height as u64)
                    .saturating_sub(1) as i32;
                let lx1 = ((((ix1 - wx0) as u64 * alloc.width as u64)
                    .div_ceil(geom.width as u64))
                    .saturating_add(1) as i32)
                    .min(alloc.width);
                let ly1 = ((((iy1 - wy0) as u64 * alloc.height as u64)
                    .div_ceil(geom.height as u64))
                    .saturating_add(1) as i32)
                    .min(alloc.height);
                if lx1 > lx0 && ly1 > ly0 {
                    self.area
                        .widget()
                        .queue_draw_area(lx0, ly0, lx1 - lx0, ly1 - ly0)?;
                }
            } else {
                self.area.widget().queue_draw()?;
            }
        }
        Ok(true)
    }

    fn show(&self, width: u32, height: u32, dpi: u32, rgb: Vec<u8>) -> UiResult {
        self.show_frame(width, height, dpi, rgb, true)
    }

    fn show_frame(
        &self,
        width: u32,
        height: u32,
        dpi: u32,
        rgb: Vec<u8>,
        redraw: bool,
    ) -> UiResult {
        if wire::pixel_bytes(width, height)? != rgb.len() {
            return Err(wire::invalid().into());
        }
        let size = frame_size(width, height, dpi);
        if self.content_size.get() != Some(size)
            && std::env::var_os("QL_TRACE_WINDOW_SIZE").is_some()
        {
            let r = self.area.widget().allocation();
            eprintln!("Shared window: {width}x{height} at {dpi} DPI, host {}x{} logical", r.width, r.height);
        }
        let first_show = self.ensure_visible(size)?;
        self.content_size.set(Some(size));
        self.direct_frame.take();

        let used_gpu = {
            let mut slot = self.fallback_dmabuf.borrow_mut();
            let fits = slot.as_mut().is_some_and(|fb| fb.resize(width, height));
            if !fits {
                *slot = FallbackDmabuf::new(width, height, &self.window);
            }
            if let Some(fb) = slot.as_mut() {
                fb.upload_rows(0, height, &rgb);
                true
            } else {
                false
            }
        };
        if used_gpu {
            self.picture.take();
        } else {
            let frame = Picture::decode(width, height, dpi, rgb)?;
            if let Err(error) = (|| -> UiResult {
                self.picture.replace(Some(frame));
                Ok(())
            })() {
                if first_show {
                    self.picture.take();
                }
                return Err(error);
            }
        }
        if redraw || first_show {
            self.area.widget().queue_draw()?;
        }
        Ok(())
    }

    #[cfg(test)]
    fn show_strip(
        &self,
        width: u32,
        height: u32,
        dpi: u32,
        y: u32,
        rows: u32,
        rgb: &[u8],
    ) -> UiResult {
        self.show_strip_rows(width, height, dpi, y, rows, rgb, true)
    }

    fn show_strip_rows(
        &self,
        width: u32,
        height: u32,
        dpi: u32,
        y: u32,
        rows: u32,
        rgb: &[u8],
        redraw: bool,
    ) -> UiResult {
        let _ = wire::pixel_bytes(width, height)?;
        if rows == 0
            || y.checked_add(rows).is_none_or(|end| end > height)
            || rgb.len() != rows as usize * width as usize * RGB_BYTES
        {
            return Err(wire::invalid().into());
        }
        self.content_size.set(Some(frame_size(width, height, dpi)));
        let updated = if let Some(fb) = self
            .fallback_dmabuf
            .borrow_mut()
            .as_mut()
            .filter(|fb| fb.width == width && fb.height == height)
        {
            fb.upload_rows(y, rows, rgb);
            true
        } else if let Some(pic) = self
            .picture
            .borrow_mut()
            .as_mut()
            .filter(|p| {
                p.width == width as usize
                    && p.rgb.len() == width as usize * height as usize * RGB_BYTES
            })
        {
            let row_bytes = width as usize * RGB_BYTES;
            let start = y as usize * row_bytes;
            let end = (y + rows) as usize * row_bytes;
            pic.rgb[start..end].copy_from_slice(rgb);
            pic.scaled = None;
            true
        } else {
            false
        };
        if !updated || !redraw {
            return Ok(());
        }
        let alloc = self.area.widget().allocation();
        if alloc.width > 1 && alloc.height > 1 {
            let ly0 = ((y as u64 * alloc.height as u64) / height as u64).saturating_sub(1) as i32;
            let ly1 = ((((y + rows) as u64 * alloc.height as u64).div_ceil(height as u64))
                .saturating_add(1) as i32)
                .min(alloc.height);
            if ly1 > ly0 {
                self.area
                    .widget()
                    .queue_draw_area(0, ly0, alloc.width, ly1 - ly0)?;
            }
        } else {
            self.area.widget().queue_draw()?;
        }
        Ok(())
    }

    fn connect_draw(&self, seamless: std::rc::Weak<Inner>) -> UiResult {
        let direct_frame = self.direct_frame.clone();
        let fallback_dmabuf = self.fallback_dmabuf.clone();
        let picture = self.picture.clone();
        let painted = self.painted.clone();
        let maximized = self.maximized.clone();
        let window = self.window.clone();
        let mark_painted = move || {
            if !painted.replace(true) {
                if let Some(inner) = seamless.upgrade() {
                    Seamless(inner).sync_focus_activity();
                }
            }
        };
        self.area.widget().connect_draw(move |draw| {
            let area = draw.widget.allocation();
            if area.width <= 0 || area.height <= 0 {
                return true;
            }
            let full_or_max =
                maximized.get() || window.is_maximized() || window.is_fullscreen();
            let radius = if full_or_max { 0.0 } else { SHARED_CORNER_RADIUS };
            let keep_aspect = !full_or_max;
            let bounds =
                PixelRect::new(area.x.into(), area.y.into(), area.width as u32, area.height as u32)
                    .ok();
            let phys_dst = bounds
                .and_then(|b| draw.context.device_scale().snap_rect(b).ok())
                .map(|r| (r.width(), r.height()));
            if let (Some(raw_frame), Some(bounds)) = (direct_frame.borrow().clone(), bounds) {
                if draw.context.target_window().ok().flatten().is_some() {
                    let frame = proportional_frame(&raw_frame, bounds, keep_aspect);
                    let crop = frame.effective_crop();
                    let linear = phys_dst != Some((crop.width(), crop.height()));
                    report(
                        draw.context
                            .paint_dmabuf_rounded(&frame, bounds, [radius; 4], linear)
                            .map_err(Into::into),
                    );
                    mark_painted();
                    return true;
                }
            }
            if let (Some(fb), Some(bounds)) = (fallback_dmabuf.borrow().as_ref(), bounds) {
                if fb.width > 0
                    && fb.height > 0
                    && draw.context.target_window().ok().flatten().is_some()
                {
                    let frame = proportional_frame(&fb.frame, bounds, keep_aspect);
                    let crop = frame.effective_crop();
                    let linear = phys_dst != Some((crop.width(), crop.height()));
                    report(
                        draw.context
                            .paint_dmabuf_rounded(&frame, bounds, [radius; 4], linear)
                            .map_err(Into::into),
                    );
                    mark_painted();
                    return true;
                }
            }
            if let Some(picture) = picture.borrow_mut().as_mut() {
                report(picture.paint_styled(area, &draw.context, radius, keep_aspect));
                mark_painted();
            }
            true
        })?;
        Ok(())
    }

    fn pointer(&self, x: f64, y: f64, held: bool) -> Option<(u32, u32)> {
        let area = self.area.widget().allocation();
        self.content_size.get()?;
        if held && area.width > 0 && area.height > 0 {
            // Keep the guest endpoint on the frame when the grab passes outside.
            return Some((drag_axis(x, area.width), drag_axis(y, area.height)));
        }
        map_pointer((area.width, area.height), (x, y))
    }
}

/// Prevent non-uniform rubber-band stretching during in-flight diagonal resizes or min-size limits.
/// When source and destination aspect ratios match within ~1.5%, returns the full frame untouched.
fn proportional_frame(frame: &DmabufFrame, bounds: PixelRect, keep_aspect: bool) -> DmabufFrame {
    if !keep_aspect || bounds.width() == 0 || bounds.height() == 0 {
        return frame.clone();
    }
    let crop = frame.effective_crop();
    let (sw, sh) = (u64::from(crop.width()), u64::from(crop.height()));
    let (dw, dh) = (u64::from(bounds.width()), u64::from(bounds.height()));
    if sw == 0 || sh == 0 {
        return frame.clone();
    }
    let lhs = sw * dh;
    let rhs = sh * dw;
    if lhs.abs_diff(rhs) * 64 <= lhs.max(rhs) {
        return frame.clone();
    }
    let (cw, ch) = if lhs > rhs {
        (((sh * dw + dh / 2) / dh).clamp(1, sw) as u32, crop.height())
    } else {
        (crop.width(), ((sw * dh + dw / 2) / dw).clamp(1, sh) as u32)
    };
    match PixelRect::new(crop.x(), crop.y(), cw, ch) {
        Ok(sub) => frame.clone().with_crop(Some(sub)),
        Err(_) => frame.clone(),
    }
}

fn mask_rounded_corners(pixels: &mut [RgbaPixel], width: u32, height: u32, radius: f32) {
    let r = radius.min(width as f32 * 0.5).min(height as f32 * 0.5);
    if r <= 0.5 || width < 2 || height < 2 {
        return;
    }
    let edge = (r.ceil() as u32).min(width / 2).min(height / 2);
    let w = width as usize;
    let h = height as usize;
    for y in 0..edge {
        let dy = r - (y as f32 + 0.5);
        for x in 0..edge {
            let dx = r - (x as f32 + 0.5);
            let dist = (dx * dx + dy * dy).sqrt();
            let cov = (r + 0.5 - dist).clamp(0.0, 1.0);
            if cov < 1.0 {
                let alpha = (255.0 * cov).round() as u8;
                for (px, py) in [
                    (x as usize, y as usize),
                    (w - 1 - x as usize, y as usize),
                    (x as usize, h - 1 - y as usize),
                    (w - 1 - x as usize, h - 1 - y as usize),
                ] {
                    let p = &mut pixels[py * w + px];
                    p.alpha = ((u16::from(p.alpha) * u16::from(alpha) + 127) / 255) as u8;
                }
            }
        }
    }
}

impl Picture {
    fn decode(width: u32, height: u32, _dpi: u32, rgb: Vec<u8>) -> UiResult<Self> {
        if wire::pixel_bytes(width, height)? != rgb.len() {
            return Err(wire::invalid().into());
        }
        // Keep the received buffer. A newer frame can replace this one before
        // HexTk paints, in which case there is no conversion or scaling work.
        Ok(Self { rgb, width: width as usize, scaled: None })
    }

    #[cfg(test)]
    fn pixels(&self, target: PixelDimensions) -> UiResult<Arc<ImagePixels>> {
        self.pixels_styled(target, 0.0, false)
    }

    fn pixels_styled(
        &self,
        target: PixelDimensions,
        phys_radius: f32,
        keep_aspect: bool,
    ) -> UiResult<Arc<ImagePixels>> {
        let src = self.rgb.as_chunks::<RGB_BYTES>().0;
        let (sw, sh) = (self.width, src.len() / self.width);
        let (w, h) = (target.width() as usize, target.height() as usize);
        let (cw, ch) = if keep_aspect && sw > 0 && sh > 0 && w > 0 && h > 0 {
            let lhs = sw as u64 * h as u64;
            let rhs = sh as u64 * w as u64;
            if lhs.abs_diff(rhs) * 64 <= lhs.max(rhs) {
                (sw, sh)
            } else if lhs > rhs {
                (((sh as u64 * w as u64 + h as u64 / 2) / h as u64).clamp(1, sw as u64) as usize, sh)
            } else {
                (sw, ((sw as u64 * h as u64 + w as u64 / 2) / w as u64).clamp(1, sh as u64) as usize)
            }
        } else {
            (sw, sh)
        };
        let rgba = |&[r, g, b]: &[u8; 3]| RgbaPixel::new(r, g, b, 255);
        let mut pixels = if (cw, ch) == (sw, sh) {
            if (sw, sh) == (w, h) {
                src.iter().map(rgba).collect()
            } else {
                crate::display::picture::scale_rgb24(&self.rgb, sw as u32, target)
            }
        } else if (cw, ch) == (w, h) {
            let mut out = Vec::with_capacity(w * h);
            for row in 0..ch {
                let start = row * sw;
                out.extend(src[start..start + cw].iter().map(rgba));
            }
            out
        } else {
            let mut sub = Vec::with_capacity(cw * ch * RGB_BYTES);
            let row_stride = sw * RGB_BYTES;
            let copy_bytes = cw * RGB_BYTES;
            for row in 0..ch {
                let start = row * row_stride;
                sub.extend_from_slice(&self.rgb[start..start + copy_bytes]);
            }
            crate::display::picture::scale_rgb24(&sub, cw as u32, target)
        };
        if phys_radius > 0.5 {
            mask_rounded_corners(&mut pixels, target.width(), target.height(), phys_radius);
        }
        let surface = CpuSurface::from_pixels(target, pixels)?;
        Ok(Arc::new(ImagePixels::new(surface, RgbProfile::Srgb)))
    }

    #[cfg(test)]
    fn paint(&mut self, area: GdkRectangle, context: &WidgetDrawContext) -> UiResult {
        self.paint_styled(area, context, 0.0, false)
    }

    fn paint_styled(
        &mut self,
        area: GdkRectangle,
        context: &WidgetDrawContext,
        radius: f32,
        keep_aspect: bool,
    ) -> UiResult {
        if area.width <= 0 || area.height <= 0 { return Ok(()); }
        let logical = PixelDimensions::new(area.width as u32, area.height as u32)?;
        let bounds = PixelRect::new(area.x.into(), area.y.into(), logical.width(), logical.height())?;
        let scale = context.device_scale();
        let snapped = scale.snap_rect(bounds)?;
        let physical = PixelDimensions::new(snapped.width(), snapped.height())?;
        let phys_radius = radius * (scale.numerator() as f32 / scale.denominator().max(1) as f32);
        let radius_key = (phys_radius * 10.0).round() as u32;
        if !self.scaled.as_ref().is_some_and(|(l, p, rk, ka, _)| {
            (*l, *p, *rk, *ka) == (logical, physical, radius_key, keep_aspect)
        }) {
            let image = Image::new_from_scaled_pixels(
                self.pixels_styled(physical, phys_radius, keep_aspect)?,
                logical,
            )?;
            image.widget().show()?;
            self.scaled = Some((logical, physical, radius_key, keep_aspect, image));
        }
        if let Some((_, _, _, _, image)) = &self.scaled {
            let widget = image.widget();
            if widget.allocation() != area {
                widget.size_allocate(area)?;
            }
            widget.draw_checked(context)?;
        }
        Ok(())
    }
}

fn frame_size(width: u32, height: u32, dpi: u32) -> (i32, i32) {
    let dpi = dpi.clamp(96, 768);
    let logical = |pixels: u32| ((pixels * 96 + dpi / 2) / dpi) as i32;
    (logical(width).max(1), logical(height).max(1))
}

fn initial_size(size: (i32, i32), desktop: Option<(f64, f64)>) -> (i32, i32) {
    let Some((w, h)) = desktop else { return logical_size(size.0, size.1) };
    let scale = (w * 0.75 / f64::from(size.0)).min(h * 0.75 / f64::from(size.1)).min(1.0);
    logical_size((f64::from(size.0) * scale).round() as i32, (f64::from(size.1) * scale).round() as i32)
}

fn drag_axis(value: f64, extent: i32) -> u32 {
    ((value / f64::from(extent)).clamp(0.0, 1.0) * COORDINATE_MAX) as u32
}

/// The entire client is live, even while waiting for a guest resize.
pub fn map_pointer(view: (i32, i32), (x, y): (f64, f64)) -> Option<(u32, u32)> {
    let (width, height) = (f64::from(view.0), f64::from(view.1));
    if !(0.0..width).contains(&x) || !(0.0..height).contains(&y) {
        return None;
    }
    Some((drag_axis(x, view.0), drag_axis(y, view.1)))
}

/// Exercise the real desktop compositor without connecting to a VM. Both sizes
/// have a bright perimeter so clipping, stale bands and missing edges are visible.
pub fn smoke(runtime: &ApplicationRuntime) -> UiResult {
    let sharing = Seamless::new(runtime, None);
    let view = sharing.make_view(&wire::AppWindow {
        owner: 0, minimized: false,
        maximized: false,
        id: 1,
        application: "test".into(),
        title: "Sharing test".into(),
        ..Default::default()
    }, None)?;
    let main = runtime.main_loop();
    let quit = main.clone();
    view.window
        .widget()
        .connect_specific_event(WidgetEventKind::Delete, move |_| {
            quit.main_quit();
            true
        })?;
    // Keep a second surface on the same connection. A protocol error when
    // retiring the shared view would also take down this test pattern.
    let session = Seamless::new(runtime, Some(&view.window));
    let vm = Uuid::new_v4();
    session.open(vm);
    let document = |maximized| wire::AppWindow {
        owner: 0, minimized: false, maximized, id: 2,
        application: "document.exe".into(), title: "Shared document".into(),
        ..Default::default()
    };
    let snapshot = move |windows| Snapshot {
        connected: true, can_close: true, enabled: vec!["document.exe".into()],
        windows, frames: vec![], icons: vec![],
    };
    let survivor = view.window.clone();
    let context = runtime.context().clone();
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
        view.show(w, h, 96, rgb)
    };
    draw(640, 360)?;
    let quit = main.clone();
    let mut pass = 0;
    main.timeout_add(3000, move || {
        pass += 1;
        if let Some(child) = session.0.views.borrow().get(&2) {
            let rect = child.area.widget().allocation();
            let phase = match pass { 2 => "normal", 3 => "maximized", _ => "restored" };
            eprintln!("Sharing test: {phase} {}x{} logical", rect.width, rect.height);
        }
        match pass {
            1 => {
                session.update(vm, snapshot(vec![document(false)]));
                if let Some(child) = session.0.views.borrow().get(&2) {
                    report(child.show(800, 450, 96, [65, 110, 180].repeat(800 * 450)));
                }
            }
            2 | 3 => { session.update(vm, snapshot(vec![document(pass == 2)])); }
            4 => { session.update(vm, snapshot(vec![])); }
            5 => {
                if let Some(native) = survivor.widget().get_window() {
                    context.spawn_local(async move {
                        match native.synchronize().await {
                            Ok(_) => eprintln!("Sharing test: surviving window synchronized after close"),
                            Err(err) => eprintln!("Sharing test: display failed after close: {err}"),
                        }
                    });
                }
            }
            6 => {
                quit.main_quit();
                return false;
            }
            _ => {}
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
    fn hexface_owns_maximize_even_with_a_sway_socket() {
        use hextk::DisplayBackend::{Wayland, X11};
        assert!(!manual_sway_placement(Some(Wayland), true, "Hexface:ubuntu"));
        assert!(!manual_sway_placement(Some(Wayland), true, "ubuntu:HEXFACE"));
        assert!(!manual_sway_placement(Some(Wayland), true, "ubuntu:GNOME"));
        assert!(manual_sway_placement(Some(Wayland), true, "sway"));
        assert!(manual_sway_placement(Some(Wayland), true, ""));
        assert!(!manual_sway_placement(Some(Wayland), false, "GNOME"));
        assert!(!manual_sway_placement(Some(X11), true, "sway"));
    }

    #[test]
    fn maximize_uses_the_matching_windows_workspace_with_panel_and_output_offset() {
        let shared = SwayWindow {
            app_id: "ql-shared-7".into(),
            title: Default::default(),
            restore: Default::default(),
        };
        let pid = std::process::id();
        let mut tree = serde_json::json!({"nodes": [{"nodes": [{
            "type": "workspace", "rect": {"x": -1920, "y": 40, "width": 1920, "height": 1040},
            "floating_nodes": [
                {"id": 1, "pid": pid, "app_id": "ql-shared-4"},
                {"id": 2, "pid": pid + 1, "app_id": "ql-shared-7"},
                {"id": 3, "pid": pid, "app_id": "ql-shared-7",
                 "rect": {"x": -1780, "y": 140, "width": 900, "height": 700}}
            ]
        }]}]});
        assert_eq!(shared.geometry(&tree), Some((3, [-1780, 140, 900, 700], [-1920, 40, 1920, 1040])));
        tree["nodes"][0]["nodes"][0]["rect"]["width"] = 0.into();
        assert_eq!(shared.geometry(&tree), None);
    }

    #[test]
    fn restore_preserves_position_unless_the_window_would_go_offscreen() {
        let area = [0, 40, 1920, 1040];
        let normal = [140, 140, 900, 700];
        assert_eq!(fit_workspace(normal, area), normal);
        assert_eq!(fit_workspace([-1780, 0, 900, 700], area), [0, 40, 900, 700]);
        assert_eq!(fit_workspace([1500, 900, 900, 700], area), [1020, 380, 900, 700]);
        assert_eq!(fit_workspace([140, 140, 3840, 2160], area), area);
    }

    #[test]
    fn resize_uses_logical_size_and_edge_detection_maps_corners_and_borders() {
        assert_eq!(logical_size(1280, 800), (1280, 800));
        assert_eq!(logical_size(50, 50), (100, 100));
        let area = GdkRectangle { x: 0, y: 0, width: 800, height: 500 };
        assert_eq!(resize_edge(area, 2.0, 2.0), Some(X11ResizeEdge::NorthWest));
        assert_eq!(resize_edge(area, 798.0, 498.0), Some(X11ResizeEdge::SouthEast));
        assert_eq!(resize_edge(area, 400.0, 2.0), Some(X11ResizeEdge::North));
        assert_eq!(resize_edge(area, 400.0, 250.0), None);
        for (x, y, cursor) in [
            (0, 250, "ew-resize"), (799, 250, "ew-resize"),
            (400, 0, "ns-resize"), (400, 499, "ns-resize"),
            (10, 1, "nwse-resize"), (798, 490, "nwse-resize"),
            (798, 1, "nesw-resize"), (1, 498, "nesw-resize"),
        ] {
            assert_eq!(resize_edge(area, x.into(), y.into()).map(resize_cursor), Some(cursor));
        }
        assert_eq!(resize_edge(area, -1.0, 8.0), None);
        assert_eq!(resize_edge(area, 800.0, 0.0), None);
        assert_eq!(drag_axis(-5.0, 800), 0);
        assert_eq!(drag_axis(805.0, 800), 65535);
    }

    #[test]
    fn scaled_strokes_keep_partial_coverage_and_native_pixels_are_exact() {
        let frame = Picture::decode(2, 2, 96,
            vec![0, 0, 0, 255, 255, 255, 255, 255, 255, 0, 0, 0]).unwrap();
        let pixels = |n| frame.pixels(PixelDimensions::new(n, n).unwrap()).unwrap();
        let native = pixels(2);
        assert_eq!(native.surface().pixels()[0].red, 0);
        assert_eq!(native.surface().pixels()[1].red, 255);
        for (n, index) in [(1, 0), (3, 4), (3, 1), (3, 3)] {
            let mid = pixels(n).surface().pixels()[index];
            assert_eq!(mid, RgbaPixel::new(127, 127, 127, 255));
        }
    }

    #[test]
    fn thin_stems_survive_reduction_and_enlargement_keeps_more_contrast() {
        let rgb = [255, 0, 0, 0].into_iter().flat_map(|v| [v; 3]).collect();
        let frame = Picture::decode(4, 1, 96, rgb).unwrap();
        let at = |w| frame.pixels(PixelDimensions::new(w, 1).unwrap()).unwrap();
        assert_eq!(at(1).surface().pixels()[0].red, 63);
        let double = at(8);
        let row = double.surface().pixels();
        assert!(row[1].red > 191 && row[1].red < 255);
        assert!(row[2].red < 64 && row[2].red > 0);
        let vertical = Picture::decode(1, 4, 96, frame.rgb).unwrap();
        let small = vertical.pixels(PixelDimensions::new(1,1).unwrap()).unwrap();
        assert_eq!(small.surface().pixels()[0].red, 63);
    }

    #[test]
    fn scaled_content_covers_client_and_preserves_native_frame() {
        let size = PixelDimensions::new(36, 36).unwrap();
        let border = RgbaPixel::new(31, 40, 97, 255);
        let surface = Rc::new(RefCell::new(CpuSurface::new(size, border).unwrap()));
        let context = WidgetDrawContext::new(surface.clone(), size.bounds());
        let color = RgbaPixel::new(236, 83, 12, 255);
        let mut picture = Picture::decode(64, 32, 96, [236, 83, 12].repeat(64 * 32)).unwrap();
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
    fn maximized_frame_fills_a_different_aspect_ratio() {
        let dims = PixelDimensions::new(32, 24).unwrap();
        let target = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::BLACK).unwrap()));
        let context = WidgetDrawContext::new(target.clone(), dims.bounds());
        let mut picture = Picture::decode(20, 10, 96, [236, 83, 12].repeat(200)).unwrap();
        picture.paint(GdkRectangle { x: 0, y: 0, width: 32, height: 24 }, &context).unwrap();
        assert!(target.borrow().pixels().iter().all(|p| p.red == 236));
    }

    #[test]
    fn partial_redraw_and_pointer_cover_the_resized_client() {
        let dimensions = PixelDimensions::new(13, 11).unwrap();
        let before = RgbaPixel::new(5, 6, 7, 255);
        let surface = Rc::new(RefCell::new(CpuSurface::new(dimensions, before).unwrap()));
        let context = WidgetDrawContext::new(surface.clone(), PixelRect::new(8, 0, 5, 11).unwrap());
        let mut picture = Picture::decode(30, 20, 96, [211, 15, 32].repeat(600)).unwrap();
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
                let mapped = map_pointer((13, 11), (x.into(), y.into()));
                if x < 8 {
                    assert_eq!(pixel, before);
                } else {
                    assert!(mapped.is_some());
                    assert_eq!(pixel, RgbaPixel::new(211, 15, 32, 255));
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
        let mut picture = Picture::decode(192, 128, 96, [72, 130, 196].repeat(192 * 128)).unwrap();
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
            pixels: QuadPixels::Shared { image, x: 0, y: 0 },
            ..
        }] = &ops.ops[..]
        else {
            panic!("expected one scaled HexTk image quad");
        };
        assert_eq!(*rect, PixelRect::new(2, 20, 96, 64).unwrap());
        let pixels = image.surface().pixels();
        assert_eq!(pixels.len(), 96 * 64);
        assert!(pixels
            .iter()
            .all(|p| *p == RgbaPixel::new(72, 130, 196, 255)));
    }

    #[test]
    fn maximized_4k_at_double_scale_keeps_the_panel_outside_the_frame() {
        use hextk::gpu::{GpuDrawList, GpuDrawOp};
        let size = PixelDimensions::new(3840, 2160).unwrap();
        let list = Rc::new(RefCell::new(GpuDrawList::new(3840, 2160, size.bounds())));
        let target = Rc::new(RefCell::new(CpuSurface::new(size, RgbaPixel::BLACK).unwrap()));
        let context = WidgetDrawContext::new(target, PixelRect::new(0, 0, 1920, 1040).unwrap())
            .with_scale(hextk::ScaleFactor::new(2, 1).unwrap()).unwrap()
            .with_direct_surface(true).with_gpu_list(list.clone());
        let mut picture = Picture::decode(1920, 996, 168, [80, 92, 123].repeat(1920 * 996)).unwrap();
        picture.paint(GdkRectangle { x: 0, y: 0, width: 1920, height: 1040 }, &context).unwrap();
        let ops = list.borrow();
        let [GpuDrawOp::ImageQuad { rect, .. }] = &ops.ops[..] else { panic!("expected one frame") };
        assert_eq!(*rect, PixelRect::new(0, 0, 3840, 2080).unwrap());
        assert!(map_pointer((1920, 1040), (1919.0, 1039.0)).is_some());
        assert!(map_pointer((1920, 1040), (1919.0, 1040.0)).is_none());
    }

    #[test]
    fn fractional_host_scale_shares_the_physical_image_without_inset() {
        use hextk::gpu::{GpuDrawList, GpuDrawOp, QuadPixels};
        let size = PixelDimensions::new(60, 36).unwrap();
        let list = Rc::new(RefCell::new(GpuDrawList::new(60, 36, size.bounds())));
        let target = Rc::new(RefCell::new(CpuSurface::new(size, RgbaPixel::BLACK).unwrap()));
        let context = WidgetDrawContext::new(target, PixelRect::new(0, 0, 40, 24).unwrap())
            .with_scale(hextk::ScaleFactor::new(3, 2).unwrap()).unwrap()
            .with_direct_surface(true)
            .with_gpu_list(list.clone());
        let mut picture = Picture::decode(32, 18, 144, [80, 92, 123].repeat(32 * 18)).unwrap();
        let area = GdkRectangle { x: 0, y: 0, width: 40, height: 24 };
        picture.paint(area, &context).unwrap();
        let ops = list.borrow();
        let [GpuDrawOp::ImageQuad {
            rect, pixels: QuadPixels::Shared { image, x: 0, y: 0 }, ..
        }] = &ops.ops[..] else { panic!("expected a single shared physical frame") };
        assert_eq!(*rect, size.bounds());
        assert_eq!(image.dimensions(), size);
    }

    #[test]
    fn sharing_error_survives_redraw_until_its_vm_recovers() {
        let sharing = Seamless::new(&ApplicationRuntime::default(), None);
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
                can_close: false,
                windows: vec![],
                enabled: vec![],
                frames: vec![],
                icons: vec![],
            }
        ));
        assert_ne!(sharing.status(), "busy");
        sharing.close();
    }

    #[test]
    fn native_window_waits_for_complete_frame_and_retains_last_good_frame() {
        let runtime = ApplicationRuntime::default();
        let sharing = Seamless::new(&runtime, None);
        let source = wire::AppWindow {
            owner: 0, minimized: false,
            maximized: false,
            id: 1,
            application: "fixture.exe".into(),
            title: "Fixture".into(),
            ..Default::default()
        };
        let view = sharing.make_view(&source, None).unwrap();
        assert!(!view.window.get_decorated());
        assert!(!view.window.snapshot().client_decorations_requested());
        assert!(!view.window.widget().is_visible());
        assert!(view.show(2, 2, 96, vec![0; 11]).is_err());
        assert!(!view.window.widget().is_visible());
        view.show(2, 2, 96, vec![123; 12]).unwrap();
        assert!(view.window.widget().is_visible());
        assert!(view.show(0, 2, 96, vec![]).is_err());
        assert_eq!(view.picture.borrow().as_ref().unwrap().rgb, vec![123; 12]);
        view.retire();
    }

    #[test]
    fn deleting_a_shared_window_only_addresses_that_guest_window() {
        let sharing = Seamless::new(&ApplicationRuntime::default(), None);
        let id = Uuid::new_v4();
        sharing.open(id);
        let snapshot = |ids: &[u64]| Snapshot {
            connected: true,
            can_close: true,
            enabled: vec!["editor.exe".into()],
            windows: ids.iter().map(|&id| wire::AppWindow {
                owner: 0, minimized: false,
                maximized: false,
                id, application: "editor.exe".into(), title: format!("Document {id}"),
                ..Default::default()
            }).collect(),
            frames: vec![],
            icons: vec![],
        };
        sharing.update(id, snapshot(&[41, 42]));
        let first = sharing.0.views.borrow()[&41].clone();
        first.show(2, 2, 96, vec![0; 12]).unwrap();
        let event = hextk::gdk_event::GdkEvent::new(GdkEventType::Delete);
        assert!(first.window.widget().emit_event(&event, true));
        let Some(Request::Applications { id: vm, change: None, inputs }) = sharing.next_request()
            else { panic!("delete must never request a workspace close or change sharing"); };
        assert_eq!(vm, id);
        assert_eq!(inputs.len(), 1);
        assert_eq!((inputs[0].kind, inputs[0].id), (wire::CLOSE_WINDOW, 41));
        // Cancel in a save prompt leaves both windows intact.
        sharing.update(id, snapshot(&[41, 42]));
        assert!(!first.window.widget().is_destroyed());
        sharing.update(id, snapshot(&[42]));
        assert!(first.window.widget().is_destroyed());
        assert!(first.picture.borrow().is_none());
        first.retire(); // repeated cleanup must leave the surviving window alone
        assert!(sharing.0.views.borrow().contains_key(&42));
        assert_eq!(sharing.machine(), Some(id));
        sharing.close();
    }

    #[test]
    fn shared_windows_group_by_application_desktop_identity_and_export_png_icon() {
        let path = r"C:\Windows\Explorer.EXE";
        assert_eq!(desktop_id(path), "org.qemulightning.Shared.explorer");
        assert_eq!(desktop_id("!?.exe"), "org.qemulightning.Shared.application");
        let rgba = [12, 34, 56, 255].repeat(4);
        let png = encode_png_rgba(2, 2, &rgba).expect("valid png");
        assert_eq!(&png[0..8], b"\x89PNG\r\n\x1a\n");
        let tmp = std::env::temp_dir().join(format!("ql-desktop-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        install_desktop_entry(
            "org.qemulightning.Shared.explorer",
            "Explorer",
            2,
            2,
            &rgba,
            true,
            &tmp,
        )
        .unwrap();
        let fallback_desktop =
            std::fs::read_to_string(tmp.join("applications/org.qemulightning.Shared.explorer.desktop"))
                .unwrap();
        assert!(fallback_desktop.contains("Exec=qemu-lightning"));
        assert!(fallback_desktop.contains("StartupNotify=false"));
        assert!(fallback_desktop.contains("org.qemulightning.Shared.explorer-fallback.png"));
        install_desktop_entry(
            "org.qemulightning.Shared.explorer",
            "Explorer",
            2,
            2,
            &rgba,
            false,
            &tmp,
        )
        .unwrap();
        let desktop = std::fs::read_to_string(tmp.join("applications/org.qemulightning.Shared.explorer.desktop")).unwrap();
        assert!(desktop.contains("StartupWMClass=org.qemulightning.Shared.explorer"));
        assert!(desktop.contains("Exec=qemu-lightning"));
        assert!(desktop.contains("NoDisplay=true"));
        assert!(desktop.contains("org.qemulightning.Shared.explorer.png"));
        assert!(tmp.join("icons/hicolor/48x48/apps/org.qemulightning.Shared.explorer.png").is_file());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn strip_updates_patch_partial_rows_in_place() {
        let runtime = ApplicationRuntime::default();
        let sharing = Seamless::new(&runtime, None);
        let source = wire::AppWindow {
            id: 9,
            application: "notepad.exe".into(),
            title: "Notepad".into(),
            ..Default::default()
        };
        let view = sharing.make_view(&source, None).unwrap();
        view.show(4, 4, 96, vec![10; 48]).unwrap();
        view.show_strip(4, 4, 96, 1, 2, &[99; 24]).unwrap();
        {
            let pic = view.picture.borrow();
            let rgb = &pic.as_ref().unwrap().rgb;
            assert_eq!(&rgb[0..12], &[10; 12]);
            assert_eq!(&rgb[12..36], &[99; 24]);
            assert_eq!(&rgb[36..48], &[10; 12]);
        }
        assert!(view.show_strip(4, 4, 96, 3, 2, &[1; 24]).is_err());
        view.retire();
    }

    #[test]
    fn guest_caption_reserves_buttons_and_client_content() {
        let size = (960, 600);
        assert!(caption_hit(size, (32767, 1800)));
        assert!(!caption_hit(size, (63500, 1800)));
        assert!(!caption_hit(size, (32767, 5000)));
    }

    #[test]
    fn initial_size_is_bounded_but_a_larger_window_has_no_dead_margins() {
        let view = (1920, 1080);
        assert_eq!(map_pointer(view, (0.0, 0.0)), Some((0, 0)));
        assert_eq!(map_pointer(view, (960.0, 540.0)), Some((32767, 32767)));
        assert_eq!(initial_size(view, Some((1280.0, 720.0))), (960, 540));
    }

    #[test]
    fn window_frame_tracks_logical_size_at_fractional_dpi() {
        for dpi in [96, 120, 144, 192] {
            assert_eq!(frame_size(960 * dpi / 96, 640 * dpi / 96, dpi), (960, 640));
        }
    }

    #[test]
    fn host_unmaximize_ignores_stale_guest_snapshot_and_keeps_resizing() -> UiResult {
        let runtime = ApplicationRuntime::default();
        let sharing = Seamless::new(&runtime, None);
        let id = Uuid::new_v4();
        sharing.open(id);
        let snap = |maximized: bool, (w, h): (u32, u32)| Snapshot {
            connected: true,
            can_close: true,
            enabled: vec!["msedge.exe".into()],
            windows: vec![wire::AppWindow {
                id: 77,
                application: "msedge.exe".into(),
                title: "Edge".into(),
                maximized,
                width: w,
                height: h,
                dpi: 96,
                ..Default::default()
            }],
            frames: vec![],
            icons: vec![],
        };

        sharing.update(id, snap(false, (965, 570)));
        let view = sharing.0.views.borrow()[&77].clone();
        view.show(2, 2, 96, vec![0; 12])?;
        view.area.widget().size_allocate(GdkRectangle {
            x: 0,
            y: 0,
            width: 965,
            height: 570,
        })?;
        let _ = sharing.next_request();

        // Maximize on guest -> synchronizes host view.maximized = true.
        sharing.update(id, snap(true, (1920, 1016)));
        assert!(view.maximized.get());

        // Host drag-unmaximizes to 1080x640 while guest snapshot in flight is still maximized.
        view.area.widget().size_allocate(GdkRectangle {
            x: 0,
            y: 0,
            width: 1080,
            height: 640,
        })?;
        sharing.on_host_maximized(77, &view, &runtime, false);
        assert!(!view.maximized.get());
        let Some(Request::Applications { inputs, .. }) = sharing.next_request() else {
            panic!("expected restore + resize inputs");
        };
        assert!(inputs.iter().any(|i| i.kind == wire::RESTORE_WINDOW && i.id == 77));
        assert!(inputs
            .iter()
            .any(|i| i.kind == wire::RESIZE && (i.a, i.b) == (1080, 640)));

        // Stale in-flight guest snapshot with maximized=true must NOT flip host back to maximized!
        sharing.update(id, snap(true, (1920, 1016)));
        assert!(!view.maximized.get());

        // Once guest finishes SC_RESTORE to its older 800x500 size, host sends catch-up RESIZE(1080, 640).
        sharing.update(id, snap(false, (800, 500)));
        let Some(Request::Applications { inputs, .. }) = sharing.next_request() else {
            panic!("expected catch-up resize");
        };
        assert_eq!(inputs.len(), 1);
        assert_eq!(
            (inputs[0].kind, inputs[0].a, inputs[0].b),
            (wire::RESIZE, 1080, 640)
        );

        // Subsequent manual host window resize continues to emit wire::RESIZE (never stuck at None).
        view.area.widget().size_allocate(GdkRectangle {
            x: 0,
            y: 0,
            width: 1200,
            height: 700,
        })?;
        let Some(Request::Applications { inputs, .. }) = sharing.next_request() else {
            panic!("expected subsequent resize");
        };
        assert_eq!(inputs.len(), 1);
        assert_eq!(
            (inputs[0].kind, inputs[0].a, inputs[0].b),
            (wire::RESIZE, 1200, 700)
        );
        sharing.close();
        Ok(())
    }

    #[test]
    fn focus_gated_rendering_renders_initial_frame_and_preserves_owned_popups() -> UiResult {
        let runtime = ApplicationRuntime::default();
        let sharing = Seamless::new(&runtime, None);
        let id = Uuid::new_v4();
        sharing.open(id);
        sharing.update(
            id,
            Snapshot {
                connected: true,
                can_close: true,
                enabled: vec!["msedge.exe".into(), "notepad.exe".into()],
                windows: vec![
                    wire::AppWindow {
                        id: 100,
                        owner: 0,
                        application: "msedge.exe".into(),
                        title: "Edge".into(),
                        width: 400,
                        height: 300,
                        dpi: 96,
                        ..Default::default()
                    },
                    wire::AppWindow {
                        id: 101,
                        owner: 100,
                        application: "msedge.exe".into(),
                        title: "Save As".into(),
                        width: 240,
                        height: 160,
                        dpi: 96,
                        ..Default::default()
                    },
                    wire::AppWindow {
                        id: 200,
                        owner: 0,
                        application: "notepad.exe".into(),
                        title: "Notepad".into(),
                        width: 400,
                        height: 300,
                        dpi: 96,
                        ..Default::default()
                    },
                ],
                frames: vec![],
                icons: vec![],
            },
        );

        // Before first paint (`painted == false`), all newly opened windows/popups render once.
        {
            let views = sharing.0.views.borrow();
            assert!(should_render_view(&views[&100], &views));
            assert!(should_render_view(&views[&101], &views));
            assert!(should_render_view(&views[&200], &views));
            views[&100].painted.set(true);
            views[&101].painted.set(true);
            views[&200].painted.set(true);
        }

        // Once painted and unfocused (e.g. Qemu-Lightning main window has focus), none render.
        {
            let views = sharing.0.views.borrow();
            assert!(!should_render_view(&views[&100], &views));
            assert!(!should_render_view(&views[&101], &views));
            assert!(!should_render_view(&views[&200], &views));
        }

        // Focusing the owned dialog (101) keeps BOTH dialog (101) AND parent (100) rendering,
        // while the unrelated shared app (200) remains paused.
        sharing.set_view_focused(101, true);
        {
            let views = sharing.0.views.borrow();
            assert!(should_render_view(&views[&100], &views));
            assert!(should_render_view(&views[&101], &views));
            assert!(!should_render_view(&views[&200], &views));
        }

        // Clearing host focus when Qemu-Lightning takes focus immediately pauses all painted views.
        sharing.clear_host_focus();
        {
            let views = sharing.0.views.borrow();
            assert!(!should_render_view(&views[&100], &views));
            assert!(!should_render_view(&views[&101], &views));
            assert!(!should_render_view(&views[&200], &views));
        }
        sharing.close();
        Ok(())
    }

    #[test]
    fn diagonal_resize_preserves_proportions_and_makes_corners_transparent() -> UiResult {
        // 175% guest DPI (168) on 1920x1080 scanout: diagonal resize to 1024x739 scales uniformly.
        let (gw, gh) = proportional_guest_size((1024, 739), Some((1920, 1080)), Some(168));
        assert_eq!((gw, gh), (788, 569));
        let host_aspect = 1024.0 / 739.0;
        let guest_aspect = gw as f64 / gh as f64;
        assert!((host_aspect - guest_aspect).abs() < 0.003);

        // Shared windows advertise 8px floating corner radius and transparent outer corner pixels.
        let runtime = ApplicationRuntime::default();
        let sharing = Seamless::new(&runtime, None);
        let view = sharing.make_view(
            &wire::AppWindow {
                id: 303,
                application: "notepad.exe".into(),
                title: "Notepad".into(),
                width: 400,
                height: 300,
                dpi: 96,
                ..Default::default()
            },
            None,
        )?;
        assert_eq!(view.window.corner_radii(400, 300), [8.0, 8.0, 8.0, 8.0]);

        let dims = PixelDimensions::new(32, 32)?;
        let img = Picture::decode(32, 32, 96, [220, 220, 220].repeat(32 * 32))?
            .pixels_styled(dims, SHARED_CORNER_RADIUS, true)?;
        assert_eq!(img.surface().pixel(0, 0), Some(RgbaPixel::new(220, 220, 220, 0)));
        assert_eq!(img.surface().pixel(31, 0), Some(RgbaPixel::new(220, 220, 220, 0)));
        assert_eq!(img.surface().pixel(0, 31), Some(RgbaPixel::new(220, 220, 220, 0)));
        assert_eq!(img.surface().pixel(31, 31), Some(RgbaPixel::new(220, 220, 220, 0)));
        assert_eq!(img.surface().pixel(16, 16), Some(RgbaPixel::new(220, 220, 220, 255)));
        view.retire();
        Ok(())
    }
}
