//! Module: lightning.manager.start
//! Purpose: Open the desktop connection, the manager window and its first style.
//! Created: 2026-12-25
//! Architecture: Runs once. Everything that lives longer moves into App.
use crate::{
    app::{App, Parts},
    clipboard,
    corners::Method,
    display::Display,
    drag, hexface, icons,
    keys::value,
    look::Look,
    photo_decoder::Photos,
    screenshot,
    session::Session,
    shortcut, sky,
    widgets::{self, StyleSource, UiResult},
    APPLICATION_ID,
};
use hextk::{
    application::ApplicationRuntime,
    css::CssProvider,
    effects::{current_effect_settings, set_effect_settings, BorderHighlightEffect, ShadowEffect},
    gdk_desktop::{GdkNativeDisplay, GdkScreen},
    gdk_event::GdkEventPayload,
    gdk_window::GDK_WINDOW_STATE_FULLSCREEN,
    overlay::Overlay,
    theme,
    toolkit_init::GtkInitialization,
    widget::WidgetEventKind,
    widget_object::OwnedWidget,
    GdkNativeDisplayManager, Window,
};
use std::{path::PathBuf, sync::Arc, time::Duration};
use uuid::Uuid;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const WINDOW_SIZE: (i32, i32) = (1180, 700);
pub(crate) const SMALLEST: (i32, i32) = (760, 520);
/// The toolkit theme lies below the application's own style sheet.
const THEME_PRIORITY: u32 = 590;
const STYLE_PRIORITY: u32 = 600;
/// Long enough for the library to load and the first picture to appear.
const SCREENSHOT_DELAY_MS: u64 = 3000;

pub struct Launch {
    pub data: PathBuf,
    pub binaries: PathBuf,
    pub accelerated: bool,
    pub machine: Option<Uuid>,
    pub smoke_sharing: bool,
    pub screenshot: Option<PathBuf>,
}

pub fn run(launch: Launch) -> UiResult {
    let manager = GdkNativeDisplayManager::new();
    let runtime = ApplicationRuntime::with_display_manager(&manager);
    let mut arguments: Vec<_> = std::env::args().take(1).collect();
    let toolkit = GtkInitialization::new(&runtime);
    let ready = runtime
        .context()
        .wait_future(toolkit.init_check(&mut arguments), CONNECT_TIMEOUT)?;

    if !ready {
        return Err("No desktop display is available.".into());
    }
    if launch.smoke_sharing {
        return crate::seamless::smoke(&runtime);
    }
    let look = hexface::look().unwrap_or_default();
    icons::set_look(&look);
    let desktop = manager
        .get_default_display()
        .ok_or("No desktop display is available.")?;
    let (width, height) = initial_window_size(&desktop);
    let window = Window::with_environment(&runtime.window_environment())?;
    window.set_wmclass(Some("qemu-lightning"), Some(APPLICATION_ID))?;
    window.set_default_size(width, height);
    window.widget().set_size_request(SMALLEST.0, SMALLEST.1);
    widgets::style(&window, "ql")?;
    let corners = Method::of(&desktop);
    let styles = StyleSource {
        screen: install_style(&runtime, &toolkit, &look)?,
        styles: toolkit.style_environment(),
        window: window.clone(),
    };

    // Asks for a window format with transparency, which corners.rs needs.
    window.set_rounded_corners(true);
    clear_window_edge();
    let overlay = Overlay::new();
    window.set_child(Some(&OwnedWidget::new(overlay.clone())))?;
    let drags = drag::Registry::default();
    let decoder = Arc::new(Photos);
    clipboard::init_context(&runtime);
    let host_clipboard = clipboard::connect(&runtime, &desktop, &window, decoder.clone());
    let session = Session::open(
        launch.data,
        launch.binaries,
        drags.clone(),
        launch.accelerated,
        decoder,
        Some(host_clipboard),
    );
    let app = App::new(Parts {
        corners,
        display: Display::new(drags)?,
        runtime: runtime.clone(),
        styles,
        overlay,
        session,
    });
    app.display().attach(&app)?;
    sky::attach(app.sky(), app.display())?;
    connect_window(&app)?;
    corners.connect(&window)?;
    app.start(launch.machine)?;
    window.widget().show_all()?;
    // HexTk realizes children before attaching the window's decoration context, so re-register
    // the drop destination here once the realized toplevel has its native work context.
    app.display().refresh_drop_target()?;
    app.set_window_icon();

    if let Some(path) = launch.screenshot {
        let target = app.clone();
        runtime
            .main_loop()
            .timeout_add(SCREENSHOT_DELAY_MS, move || {
                widgets::report(screenshot::save(target.window(), &path));
                target.request_close();
                false
            })?;
    }
    runtime.main_loop().main()?;
    Ok(())
}

/// The window paints its own edge and corners. HexTk's shadow strips follow smaller corners and
/// would show through the transparent ones.
fn clear_window_edge() {
    let effects = current_effect_settings();
    let shadows = ShadowEffect {
        enabled: false,
        ..effects.shadows
    };
    let rim = BorderHighlightEffect {
        enabled: false,
        ..effects.border_highlights
    };
    set_effect_settings(effects.with_shadows(shadows).with_border_highlights(rim));
}

fn install_style(
    runtime: &ApplicationRuntime,
    toolkit: &GtkInitialization,
    look: &Look,
) -> UiResult<GdkScreen> {
    let styles = toolkit.style_environment();
    let screen = runtime
        .display_manager()
        .get_default_display()
        .ok_or("No desktop display is available.")?
        .get_default_screen()
        .identity();
    theme::set_theme(look.theme());
    theme::default_style_engine().bind_screen_with_priority(&styles, &screen, THEME_PRIORITY);
    let provider = CssProvider::new();
    provider.load_from_data(&look.css(), STYLE_PRIORITY)?;
    styles.add_css_provider_for_screen(&screen, &provider, STYLE_PRIORITY);
    Ok(screen)
}

/// Whether `window` currently holds desktop focus, preserving focus during its own popup/menu grabs.
pub(crate) fn window_has_focus(window: &Window) -> bool {
    if window
        .widget()
        .get_state_flags()
        .contains(hextk::widget::WidgetStateFlags::BACKDROP)
    {
        return false;
    }
    window.is_active() || window.has_toplevel_focus()
}

fn connect_window(app: &App) -> UiResult {
    const WINDOW_STATE_FOCUSED: u32 = 1 << 7;
    let widget = app.window().widget();
    {
        let sync = {
            let target = app.clone();
            move || {
                if target.window().widget().is_destroyed() {
                    return;
                }
                let focused = window_has_focus(target.window());
                if focused {
                    target.seamless().clear_host_focus();
                }
                target.display().set_window_focused(focused);
            }
        };
        let sync_active = sync.clone();
        widget.connect_notify(Some("is-active"), move |_| sync_active());
        widget.connect_notify(Some("has-toplevel-focus"), move |_| sync());
    }
    let target = app.clone();
    widget.connect_specific_event(WidgetEventKind::ButtonPress, move |_| {
        target.seamless().clear_host_focus();
        target.display().set_window_focused(true);
        false
    })?;
    let target = app.clone();
    widget.connect_specific_event(WidgetEventKind::Delete, move |event| {
        if let Some(source) = event.event.get_window() {
            let owner = target.window().widget().get_window();
            if owner.is_none_or(|w| u64::from(w.native_window().id()) != source.native_id()) {
                return true;
            }
        }
        target.request_close();
        true
    })?;
    let target = app.clone();
    widget.connect_specific_event(WidgetEventKind::WindowState, move |event| {
        if let GdkEventPayload::WindowState {
            changed_mask,
            new_window_state,
        } = event.event.payload()
        {
            if *changed_mask & GDK_WINDOW_STATE_FULLSCREEN != 0 {
                target.sync_fullscreen(*new_window_state & GDK_WINDOW_STATE_FULLSCREEN != 0);
            }
            if *changed_mask & WINDOW_STATE_FOCUSED != 0 {
                if *new_window_state & WINDOW_STATE_FOCUSED != 0 {
                    target.seamless().clear_host_focus();
                    target.display().set_window_focused(true);
                } else {
                    let check = target.clone();
                    target.context().post(move || {
                        if !check.window().widget().is_destroyed()
                            && !window_has_focus(check.window())
                        {
                            check.display().set_window_focused(false);
                        }
                    });
                }
            }
        }
        false
    })?;
    let target = app.clone();
    widget.connect_specific_event(WidgetEventKind::KeyPress, move |event| {
        let GdkEventPayload::Key { state, keyval, .. } = event.event.payload() else {
            return false;
        };
        if target.capture_shortcut_key(*state, *keyval) {
            return true;
        }
        if *keyval == value::ESCAPE && target.dismiss_modal() {
            return true;
        }
        if shortcut::release().matches(*state, *keyval) {
            target.display().release_input();
            return true;
        }
        if shortcut::Shortcut::QUIT.matches(*state, *keyval) {
            target.request_close();
            return true;
        }
        if shortcut::current().matches(*state, *keyval) {
            target.toggle_fullscreen();
            return true;
        }
        false
    })?;
    Ok(())
}

/// Size the initial window proportionally to the active monitor's logical workarea so it
/// matches the display's aspect ratio (e.g. 16:9, 16:10, ultrawide) without overflowing it.
fn initial_window_size(desktop: &GdkNativeDisplay) -> (i32, i32) {
    let (width, height) = work_area(desktop);
    proportional_window_size(width, height)
}

pub(crate) fn work_area(desktop: &GdkNativeDisplay) -> (f64, f64) {
    if let Some(monitor) = desktop
        .get_primary_monitor()
        .or_else(|| desktop.get_monitor(0))
    {
        let snapshot = monitor.snapshot();
        let scale = f64::from(snapshot.scale.numerator()) / f64::from(snapshot.scale.denominator());
        let scaled_w = f64::from(snapshot.native_bounds.width()) / scale.max(1.0);
        let scaled_h = f64::from(snapshot.native_bounds.height()) / scale.max(1.0);
        let area = if snapshot.workarea.width > 0.0 && snapshot.workarea.height > 0.0 {
            snapshot.workarea
        } else {
            snapshot.geometry
        };
        let width = if area.width > 0.0 {
            area.width.min(scaled_w)
        } else {
            scaled_w
        };
        let height = if area.height > 0.0 {
            area.height.min(scaled_h)
        } else {
            scaled_h
        };
        if width > 0.0 && height > 0.0 {
            return (width, height);
        }
    }
    let screen = desktop.get_default_screen();
    (screen.get_width(), screen.get_height())
}

fn proportional_window_size(screen_width: f64, screen_height: f64) -> (i32, i32) {
    // Fixed window chrome around the display canvas (sidebar + main padding/borders on X;
    // titlebar + tab strip + display footer + main gap/padding/borders on Y). Sizing the
    // *display canvas* to match the monitor's aspect ratio eliminates top/bottom or
    // left/right black bars while keeping the outer window below Mutter's ~80% threshold.
    const CHROME_WIDTH: f64 = 316.0;
    const CHROME_HEIGHT: f64 = 206.0;
    const TARGET_FRACTION: f64 = 0.725;
    const MAX_FRACTION: f64 = 0.76;

    if !screen_width.is_finite()
        || !screen_height.is_finite()
        || screen_width < f64::from(SMALLEST.0)
        || screen_height < f64::from(SMALLEST.1)
    {
        return WINDOW_SIZE;
    }
    let aspect = screen_width / screen_height;
    let max_width = (screen_width * MAX_FRACTION).floor().max(f64::from(SMALLEST.0));
    let max_height = (screen_height * MAX_FRACTION).floor().max(f64::from(SMALLEST.1));
    let budget_w = (screen_width * TARGET_FRACTION - CHROME_WIDTH)
        .min(max_width - CHROME_WIDTH)
        .max(f64::from(SMALLEST.0) - CHROME_WIDTH);
    let budget_h = (screen_height * TARGET_FRACTION - CHROME_HEIGHT)
        .min(max_height - CHROME_HEIGHT)
        .max(f64::from(SMALLEST.1) - CHROME_HEIGHT);

    let max_canvas_h = (budget_w / aspect).min(budget_h).floor() as i32;
    let min_canvas_h = (max_canvas_h - 16).max(1);
    let mut best_w = (f64::from(max_canvas_h) * aspect).round() as i32;
    let mut best_h = max_canvas_h.max(1);
    let mut best_err = f64::INFINITY;

    for h in (min_canvas_h..=max_canvas_h).rev() {
        let w = (f64::from(h) * aspect).round() as i32;
        if f64::from(w) <= budget_w + 0.5 && w > 0 {
            let err = (f64::from(w) / f64::from(h) - aspect).abs();
            if err < best_err - 1e-9 {
                best_err = err;
                best_w = w;
                best_h = h;
                if err < 1e-9 {
                    break;
                }
            }
        }
    }
    let width = (best_w + CHROME_WIDTH as i32).clamp(SMALLEST.0, max_width as i32);
    let height = (best_h + CHROME_HEIGHT as i32).clamp(SMALLEST.1, max_height as i32);
    (width, height)
}

#[cfg(test)]
mod size_tests {
    use super::*;

    #[test]
    fn proportional_window_matches_screen_aspect_ratio() {
        // Inner display canvas (window - chrome 316x206) matches exact screen aspect ratio.
        let (w, h) = proportional_window_size(1920.0, 1080.0);
        assert_eq!((w - 316, h - 206), (1024, 576)); // exact 16:9
        assert_eq!((w, h), (1340, 782));

        let (w, h) = proportional_window_size(2560.0, 1440.0);
        assert_eq!((w - 316, h - 206), (1488, 837)); // exact 16:9

        let (w, h) = proportional_window_size(1680.0, 1050.0);
        assert_eq!((w - 316, h - 206), (888, 555)); // exact 16:10

        assert_eq!(proportional_window_size(0.0, 0.0), WINDOW_SIZE);
    }
}
